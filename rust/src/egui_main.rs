#![cfg_attr(windows, windows_subsystem = "windows")]

mod egui_automation;

use eframe::egui;
use encoding_rs::WINDOWS_1252;
use git_gui_rust_core::{
    BlameLine, CancellationToken, CloneMode, CommitSummary, ConflictSide, DiffOptions, FileStatus,
    GuiTool, GuiToolConfigScope, MergeResult, ParentBlame, Repository, RepositorySnapshot,
    RevertUndo, SpellCheckIssue, TreeFile, UpstreamStatus, WorktreeInfo, append_signoff,
    background_command, diff_hunk_patch, git_config_output, replace_spelling_issue,
};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::{self, Read};
use std::ops::RangeInclusive;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;
use std::time::{Duration, Instant};

const SESSION_VERSION: u32 = 4;

#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum TabGrouping {
    #[default]
    Repository,
    Story,
    None,
}

#[derive(Debug, Eq, PartialEq, Serialize, Deserialize)]
struct StoryAssignment {
    repository: String,
    story_id: String,
}

#[derive(Debug, Eq, PartialEq, Serialize, Deserialize)]
struct SavedSession {
    version: u32,
    repositories: Vec<String>,
    active_repository: String,
    #[serde(default)]
    story_overrides: Vec<StoryAssignment>,
    #[serde(default)]
    group_by_story: bool,
    #[serde(default)]
    tab_grouping: Option<TabGrouping>,
    #[serde(default)]
    expanded_worktrees: Vec<String>,
    #[serde(default)]
    recent_repositories: Vec<String>,
}

fn is_valid_story_id(story_id: &str) -> bool {
    !story_id.is_empty()
        && !story_id.starts_with('0')
        && story_id.bytes().all(|byte| byte.is_ascii_digit())
}

fn read_session_file(path: &Path) -> io::Result<Option<SavedSession>> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let session: SavedSession = serde_json::from_slice(&bytes)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    if !matches!(session.version, 1 | 2 | 3 | SESSION_VERSION) || session.repositories.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "unsupported or empty repository session",
        ));
    }
    Ok(Some(session))
}

fn write_session_file(path: &Path, session: &SavedSession) -> io::Result<()> {
    let parent = path.parent().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "session file has no parent directory",
        )
    })?;
    fs::create_dir_all(parent)?;
    let bytes = serde_json::to_vec(session)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    let temporary_path = path.with_extension(format!("tmp-{}", std::process::id()));
    fs::write(&temporary_path, bytes)?;
    if path.exists() {
        fs::remove_file(path)?;
    }
    if let Err(error) = fs::rename(&temporary_path, path) {
        let _ = fs::remove_file(temporary_path);
        return Err(error);
    }
    Ok(())
}

fn default_session_file() -> Option<PathBuf> {
    std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .map(|path| path.join("GitGuiRust").join("session.json"))
}

#[derive(Clone)]
enum Selection {
    File {
        path: PathBuf,
        staged: bool,
        index_status: char,
    },
    Commit(String),
}

#[derive(Clone)]
enum Confirmation {
    Discard(PathBuf),
    DiscardSelected(Vec<PathBuf>),
    RevertHunk {
        path: PathBuf,
        hunk_index: usize,
        expected_patch: String,
        options: DiffOptions,
    },
    RevertLine {
        path: PathBuf,
        change_index: usize,
        expected_line: String,
        options: DiffOptions,
    },
    RevertLines {
        path: PathBuf,
        changes: Vec<(usize, String)>,
        options: DiffOptions,
    },
    DeleteBranch(String),
    ResetHard,
    RemoveRemote(String),
    DeleteTag(String),
    PushTag {
        remote: String,
        name: String,
    },
    DeleteRemoteTag {
        remote: String,
        name: String,
    },
    AbortMerge,
    Push {
        remote: String,
        branch: String,
        set_upstream: bool,
        force_with_lease: bool,
    },
    ResolveConflict {
        path: PathBuf,
        side: ConflictSide,
        index_only: bool,
    },
    RunMergeTool(PathBuf),
    StageWithMarkers(PathBuf),
    StageAllWithConflicts(usize),
    StageSelectedWithConflicts(Vec<PathBuf>),
    StageUntracked(usize),
    CompressDatabase,
    DeleteRemoteBranches {
        remote: String,
        branches: Vec<String>,
        merged_into: Option<String>,
    },
    Commit {
        message: String,
        amend: bool,
    },
    RunTool {
        tool: ResolvedGuiTool,
        filename: String,
        current_branch: String,
        args: String,
        revision: String,
    },
}

#[derive(Clone, Debug)]
struct ResolvedGuiTool {
    config: GuiTool,
    display_name: String,
    command: String,
}

#[derive(Debug)]
struct BranchData {
    local: Vec<String>,
    remote: Vec<String>,
    tags: Vec<String>,
    unmerged_revisions: Result<Vec<String>, String>,
    tools: Result<(Vec<ResolvedGuiTool>, Option<String>), String>,
}

#[derive(Default)]
struct GuiToolDraft {
    name: String,
    command: String,
    global: bool,
    title: String,
    prompt: String,
    confirm: bool,
    needs_file: bool,
    no_console: bool,
    no_rescan: bool,
    ask_args: bool,
    arg_prompt: String,
    ask_revision: bool,
    rev_prompt: String,
    rev_unmerged: bool,
}

enum ToolDialog {
    Add(GuiToolDraft),
    Remove {
        scopes: Vec<GuiToolConfigScope>,
        selected: Option<String>,
    },
}

#[derive(Default)]
struct GuiToolMenuNode {
    tool_index: Option<usize>,
    children: std::collections::BTreeMap<String, GuiToolMenuNode>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DiffLineKind {
    Metadata,
    Hunk,
    Context,
    Addition,
    Deletion,
}

const DIFF_ROW_HEIGHT: f32 = 18.0;

#[derive(Clone, Copy)]
struct DiffDisplayLine<'a> {
    old_line: Option<usize>,
    new_line: Option<usize>,
    change_index: Option<usize>,
    hunk_index: Option<usize>,
    kind: DiffLineKind,
    text: &'a str,
}

#[derive(Clone, Copy)]
struct DiffMapMarker {
    change_index: usize,
    hunk_index: usize,
    line: usize,
    kind: DiffLineKind,
}

#[derive(Debug, Eq, PartialEq)]
struct StoryDetails {
    id: String,
    title: String,
    state: String,
    description: String,
    url: String,
}

#[derive(Default)]
enum StoryDetailsState {
    #[default]
    Idle,
    Loading,
    Ready(StoryDetails),
    Error(String),
}

#[derive(Default)]
enum WorktreesState {
    #[default]
    Idle,
    Loading,
    Loaded,
    Error(String),
}

fn parse_story_details_json(
    output: &str,
    requested_id: &str,
    organization: &str,
) -> Result<StoryDetails, String> {
    let item: serde_json::Value =
        serde_json::from_str(output).map_err(|error| format!("Invalid Azure CLI JSON: {error}"))?;
    let id = item["id"]
        .as_u64()
        .map(|value| value.to_string())
        .or_else(|| item["id"].as_str().map(str::to_owned))
        .ok_or_else(|| "Azure CLI response omitted the work item ID.".to_owned())?;
    if id != requested_id {
        return Err("Azure CLI returned a different work item ID.".to_owned());
    }
    let fields = item["fields"]
        .as_object()
        .ok_or_else(|| "Azure CLI response omitted work item fields.".to_owned())?;
    let title = fields
        .get("System.Title")
        .and_then(serde_json::Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| "Azure CLI response omitted the work item title.".to_owned())?
        .to_owned();
    let state = fields
        .get("System.State")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let description_html = fields
        .get("System.Description")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default();
    let criteria_html = fields
        .get("Microsoft.VSTS.Common.AcceptanceCriteria")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default();
    let reproduction_html = fields
        .get("Microsoft.VSTS.TCM.ReproSteps")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default();
    let mut description = html_to_text(description_html)?;
    let criteria = html_to_text(criteria_html)?;
    let reproduction = html_to_text(reproduction_html)?;
    if !criteria.is_empty() {
        if !description.is_empty() {
            description.push_str("\n\n");
        }
        description.push_str("Acceptance criteria\n");
        description.push_str(&criteria);
    }
    if !reproduction.is_empty() {
        if !description.is_empty() {
            description.push_str("\n\n");
        }
        description.push_str("Reproduction steps\n");
        description.push_str(&reproduction);
    }
    if description.is_empty() {
        description = "No description or acceptance criteria.".to_owned();
    }
    Ok(StoryDetails {
        id: id.clone(),
        title,
        state,
        description,
        url: format!("{organization}/_workitems/edit/{id}"),
    })
}

fn html_to_text(html: &str) -> Result<String, String> {
    if html.trim().is_empty() {
        return Ok(String::new());
    }
    html2text::from_read(html.as_bytes(), 88).map_err(|error| error.to_string())
}

fn fetch_story_details(story_id: &str, organization: &str) -> Result<StoryDetails, String> {
    let mut command = if cfg!(windows) {
        let mut command = background_command("cmd.exe");
        command.args([
            "/d",
            "/s",
            "/c",
            &format!(
                "az boards work-item show --id {story_id} --organization {organization} --detect false --output json --only-show-errors"
            ),
        ]);
        command
    } else {
        let mut command = background_command("az");
        command.args([
            "boards",
            "work-item",
            "show",
            "--id",
            story_id,
            "--organization",
            organization,
            "--detect",
            "false",
            "--output",
            "json",
            "--only-show-errors",
        ]);
        command
    };
    command
        .env("AZURE_CORE_NO_COLOR", "true")
        .env("PYTHONIOENCODING", "utf-8")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command
        .spawn()
        .map_err(|error| format!("Could not start Azure CLI: {error}"))?;
    let mut stdout = child
        .stdout
        .take()
        .ok_or_else(|| "Azure CLI stdout was unavailable.".to_owned())?;
    let mut stderr = child
        .stderr
        .take()
        .ok_or_else(|| "Azure CLI stderr was unavailable.".to_owned())?;
    let stdout_reader = thread::spawn(move || {
        let mut bytes = Vec::new();
        stdout.read_to_end(&mut bytes).map(|_| bytes)
    });
    let stderr_reader = thread::spawn(move || {
        let mut bytes = Vec::new();
        stderr.read_to_end(&mut bytes).map(|_| bytes)
    });
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if started.elapsed() < Duration::from_secs(45) => {
                thread::sleep(Duration::from_millis(25));
            }
            Ok(None) => {
                stop_story_process(&mut child);
                return Err("Azure CLI timed out. Use Refresh to retry.".to_owned());
            }
            Err(error) => {
                stop_story_process(&mut child);
                return Err(format!("Could not wait for Azure CLI: {error}"));
            }
        }
    };
    let stdout = stdout_reader
        .join()
        .map_err(|_| "Azure CLI output reader stopped unexpectedly.".to_owned())?
        .map_err(|error| error.to_string())?;
    let stderr = stderr_reader
        .join()
        .map_err(|_| "Azure CLI error reader stopped unexpectedly.".to_owned())?
        .map_err(|error| error.to_string())?;
    if !status.success() {
        return Err(format!(
            "Azure CLI lookup failed. Check sign-in and organization, then retry.\n{}",
            String::from_utf8_lossy(&stderr).trim()
        ));
    }
    let output = decode_azure_cli_output(&stdout);
    parse_story_details_json(&output, story_id, organization)
}

fn decode_azure_cli_output(output: &[u8]) -> String {
    match String::from_utf8(output.to_vec()) {
        Ok(output) => output,
        Err(_) => WINDOWS_1252.decode(output).0.into_owned(),
    }
}

fn read_default_ado_organization() -> io::Result<Option<String>> {
    #[cfg(test)]
    {
        return Ok(None);
    }
    #[cfg(not(test))]
    {
        let output = if cfg!(windows) {
            let mut command = background_command("cmd.exe");
            command.args(["/d", "/s", "/c", "az devops configure --list"]);
            command.output()?
        } else {
            background_command("az")
                .args(["devops", "configure", "--list"])
                .output()?
        };
        if !output.status.success() {
            if output.status.code() == Some(1) {
                return Ok(None);
            }
            return Err(io::Error::other(format!(
                "Could not read Azure DevOps CLI defaults: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            )));
        }
        Ok(parse_default_ado_organization(&String::from_utf8_lossy(
            &output.stdout,
        )))
    }
}

fn parse_default_ado_organization(output: &str) -> Option<String> {
    output.lines().find_map(|line| {
        let (key, value) = line.split_once('=')?;
        if key.trim() != "organization" {
            return None;
        }
        let organization = value.trim().trim_end_matches('/');
        valid_ado_organization_url(organization).then(|| organization.to_owned())
    })
}

fn valid_ado_organization_url(value: &str) -> bool {
    let valid_name = |name: &str| {
        !name.is_empty()
            && name
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
    };
    value
        .strip_prefix("https://dev.azure.com/")
        .is_some_and(|name| valid_name(name))
        || value
            .strip_prefix("https://")
            .and_then(|host| host.strip_suffix(".visualstudio.com"))
            .is_some_and(valid_name)
}

fn stop_story_process(child: &mut std::process::Child) {
    if cfg!(windows) {
        let _ = background_command("taskkill")
            .args(["/PID", &child.id().to_string(), "/T", "/F"])
            .output();
    }
    let _ = child.kill();
    let _ = child.wait();
}

#[derive(Default)]
struct DiffSearch {
    query: String,
    match_rows: Vec<usize>,
    selected_match: usize,
    cached_query: String,
    cached_revision: u64,
    cached_hunk: usize,
    scroll_pending: bool,
}

impl DiffSearch {
    fn update(&mut self, rows: &[DiffDisplayLine<'_>], revision: u64, hunk: usize) {
        if self.cached_query == self.query
            && self.cached_revision == revision
            && self.cached_hunk == hunk
        {
            return;
        }
        self.match_rows = find_diff_matches(rows, &self.query);
        self.selected_match = 0;
        self.scroll_pending = !self.match_rows.is_empty();
        self.cached_query.clone_from(&self.query);
        self.cached_revision = revision;
        self.cached_hunk = hunk;
    }

    fn next(&mut self) {
        if !self.match_rows.is_empty() {
            self.selected_match = (self.selected_match + 1) % self.match_rows.len();
            self.scroll_pending = true;
        }
    }

    fn previous(&mut self) {
        if !self.match_rows.is_empty() {
            self.selected_match =
                (self.selected_match + self.match_rows.len() - 1) % self.match_rows.len();
            self.scroll_pending = true;
        }
    }

    fn active_row(&self) -> Option<usize> {
        self.match_rows.get(self.selected_match).copied()
    }
}

enum Action {
    Refresh,
    ShowConflictBase(PathBuf),
    ShowBlameCommit(String),
    ShowBlameHistory(String),
    OpenBlameHistory(String),
    ExploreWorkingCopy,
    OpenGitBash,
    VisualizeHistory(Option<String>),
    BlameParent {
        revision: String,
        path: PathBuf,
        line: BlameLine,
    },
    BlameBack,
    ToggleSubmodule(PathBuf),
    BlameFile {
        revision: String,
        file: TreeFile,
    },
    LoadTree(String),
    LoadWorkingTree,
    PreviewBlob {
        revision: String,
        file: TreeFile,
    },
    PreviewWorkingFile(PathBuf),
    SwitchBranch(String),
    CreateBranch,
    MergeBranch(String),
    DeleteBranch(String),
    AskReset,
    RenameBranch {
        old_name: String,
        new_name: String,
    },
    AbortMerge,
    SelectFile {
        path: PathBuf,
        index_status: char,
        staged: bool,
    },
    ExtendFileSelection {
        path: PathBuf,
        index_status: char,
        staged: bool,
        toggle: bool,
    },
    SelectCommit(String),
    SetDiffOptions {
        context_lines: u8,
        whole_file: bool,
        ignore_whitespace: bool,
    },
    SetFileEncoding {
        path: PathBuf,
        encoding: Option<String>,
    },
    CheckSpelling,
    ApplyHunk {
        path: PathBuf,
        hunk_index: usize,
        unstage: bool,
    },
    ApplyLine {
        path: PathBuf,
        change_index: usize,
        expected_line: String,
        unstage: bool,
    },
    ApplyLines {
        path: PathBuf,
        changes: Vec<(usize, String)>,
        unstage: bool,
    },
    AskRevertHunk {
        path: PathBuf,
        hunk_index: usize,
    },
    AskRevertLine {
        path: PathBuf,
        change_index: usize,
        expected_line: String,
    },
    AskRevertLines {
        path: PathBuf,
        changes: Vec<(usize, String)>,
    },
    UndoLastRevert,
    Stage(PathBuf),
    StageSelected(Vec<PathBuf>),
    Unstage(PathBuf),
    UnstageSelected(Vec<PathBuf>),
    StageAll,
    UnstageAll,
    AskDiscard(PathBuf),
    AskDiscardSelected(Vec<PathBuf>),
    SetAmend(bool),
    Commit,
    SignOff,
    Fetch,
    Pull,
    AskPush,
    AddRemote {
        name: String,
        url: String,
    },
    AskRemoveRemote,
    AskDeleteRemoteBranches(Vec<String>),
    ShowDatabaseStatistics,
    AskCompressDatabase,
    VerifyDatabase,
    CreateTag {
        name: String,
        target: String,
        message: Option<String>,
        signed: bool,
    },
    AskDeleteTag(String),
    LoadRemoteTags(String),
    AskPushTag {
        remote: String,
        name: String,
    },
    AskDeleteRemoteTag {
        remote: String,
        name: String,
    },
    CancelOperation,
    RunTool(String),
    AskResolveConflict {
        path: PathBuf,
        side: ConflictSide,
    },
    AskRunMergeTool(PathBuf),
}

/// Git work that runs on the per-tab operation worker, followed by a status snapshot.
#[derive(Clone, Debug)]
enum GitOperation {
    Refresh,
    CheckSpelling(String),
    ShowConflictBase(PathBuf),
    ShowBlameCommit(String),
    ShowBlameHistory(String),
    OpenBlameHistory(String),
    ExploreWorkingCopy,
    OpenGitBash,
    VisualizeHistory(Option<String>),
    BlameParent {
        revision: String,
        path: PathBuf,
        line: BlameLine,
    },
    BlameFile {
        revision: String,
        file: TreeFile,
    },
    LoadSubmoduleStatus(PathBuf),
    LoadTree(String),
    LoadWorkingTree,
    PreviewBlob {
        revision: String,
        file: TreeFile,
    },
    PreviewWorkingFile(PathBuf),
    LoadRemoteTags(String),
    PushTag {
        remote: String,
        name: String,
    },
    DeleteRemoteTag {
        remote: String,
        name: String,
    },
    CreateTag {
        name: String,
        target: String,
        message: Option<String>,
        signed: bool,
    },
    DeleteTag(String),
    SwitchBranch(String),
    CreateBranch {
        branch: String,
        tracking_start: Option<String>,
    },
    MergeBranch(String),
    DeleteBranch(String),
    RenameBranch {
        old_name: String,
        new_name: String,
    },
    DeleteRemoteBranches {
        remote: String,
        branches: Vec<String>,
        merged_into: Option<String>,
    },
    ShowDatabaseStatistics,
    CompressDatabase,
    ResetHard,
    VerifyDatabase,
    AbortMerge,
    ApplyHunk {
        path: PathBuf,
        hunk_index: usize,
        unstage: bool,
        options: DiffOptions,
    },
    ApplyLine {
        path: PathBuf,
        change_index: usize,
        expected_line: String,
        unstage: bool,
        options: DiffOptions,
    },
    ApplyLines {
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
    RevertLine {
        path: PathBuf,
        change_index: usize,
        expected_line: String,
        options: DiffOptions,
    },
    RevertLines {
        path: PathBuf,
        changes: Vec<(usize, String)>,
        options: DiffOptions,
    },
    UndoRevert(Arc<RevertUndo>),
    Stage(PathBuf),
    StageSelected(Vec<PathBuf>),
    Unstage(PathBuf),
    UnstageSelected(Vec<PathBuf>),
    StageAll,
    StageTracked,
    UnstageAll,
    Discard(PathBuf),
    DiscardSelected(Vec<PathBuf>),
    Commit {
        message: String,
        amend: bool,
    },
    SignOff(String),
    PrepareAmend,
    LeaveAmend(String),
    Fetch {
        remote: String,
        prune: bool,
    },
    Pull,
    AddRemote {
        name: String,
        url: String,
    },
    RemoveRemote(String),
    Push {
        remote: String,
        set_upstream: bool,
        force_with_lease: bool,
    },
    RunTool {
        config: GuiTool,
        display_name: String,
        command: String,
        filename: String,
        current_branch: String,
        args: String,
        revision: String,
    },
    AddGuiTool {
        tool: GuiTool,
        global: bool,
    },
    RemoveGuiTool(String),
    ResolveConflict {
        path: PathBuf,
        side: ConflictSide,
        index_only: bool,
    },
    RunMergeTool(PathBuf),
}

impl GitOperation {
    fn is_network(&self) -> bool {
        matches!(
            self,
            Self::Fetch { .. }
                | Self::Pull
                | Self::Push { .. }
                | Self::DeleteRemoteBranches { .. }
                | Self::LoadRemoteTags(_)
                | Self::PushTag { .. }
                | Self::DeleteRemoteTag { .. }
        )
    }
}

#[derive(Debug)]
struct DiffData {
    text: String,
    uses_textconv: bool,
    legacy_encoding: Option<&'static str>,
}

#[derive(Debug, Default)]
struct OperationEffects {
    include_history: bool,
    skip_refresh: bool,
    select_file: Option<(PathBuf, bool)>,
    message: Option<String>,
    updated_commit_message: Option<String>,
    amend_message: Option<String>,
    amend_author: Option<Option<String>>,
    clear_branch_name: bool,
    clear_commit_message: bool,
    revert_undo: Option<Arc<RevertUndo>>,
    clear_revert_undo: bool,
    tool_output: Option<(String, String)>,
    reload_branches: bool,
    close_remote_dialog: bool,
    clear_tag_draft: bool,
    remote_tags: Option<(String, Vec<String>)>,
    invalidate_remote_tags: Option<String>,
    tree_files: Option<(String, Vec<TreeFile>)>,
    working_tree_files: Option<Vec<PathBuf>>,
    blob_preview: Option<(String, PathBuf, FilePreview)>,
    working_tree_preview: Option<(PathBuf, FilePreview)>,
    conflict_base_preview: Option<(PathBuf, String)>,
    blame_commit_preview: Option<(String, String)>,
    blame_history_preview: Option<BlameHistoryPreview>,
    parent_blame: Option<ParentBlameResult>,
    spelling_result: Option<(String, Vec<SpellCheckIssue>)>,
    submodule_status: Option<(PathBuf, Vec<FileStatus>)>,
}

struct RefreshData {
    snapshot: RepositorySnapshot,
    prepared_commit_message: Result<Option<String>, String>,
    /// Present only for full refreshes, which also reload history and repository metadata.
    full: Option<FullRefreshData>,
}

struct FullRefreshData {
    ado_organization: Result<Option<String>, String>,
    ado_repository_web_url: Result<Option<String>, String>,
    head_commit_id: Result<Option<String>, String>,
    remotes: Result<Vec<String>, String>,
}

enum OperationOutcome {
    Failed(String),
    Cancelled {
        refresh: Result<RefreshData, String>,
    },
    Completed {
        effects: OperationEffects,
        refresh: Option<Result<RefreshData, String>>,
    },
}

fn perform_git_operation(
    repository: &Repository,
    operation: GitOperation,
    cancellation: &CancellationToken,
) -> io::Result<OperationEffects> {
    let mut effects = OperationEffects::default();
    match operation {
        GitOperation::Refresh => effects.include_history = true,
        GitOperation::ShowBlameCommit(commit_id) => {
            let patch = repository.commit_diff(&commit_id)?;
            effects.message = Some(format!("Loaded commit '{commit_id}'."));
            effects.blame_commit_preview = Some((commit_id, patch));
            effects.skip_refresh = true;
        }
        GitOperation::ShowBlameHistory(commit_id) => {
            let (radius, commits) = repository.blame_history_commits(&commit_id)?;
            effects.message = Some(format!(
                "Loaded {} nearby commit(s) for '{commit_id}'.",
                commits.len()
            ));
            effects.blame_history_preview = Some(BlameHistoryPreview {
                commit_id,
                radius,
                commits,
            });
            effects.skip_refresh = true;
        }
        GitOperation::OpenBlameHistory(commit_id) => {
            repository.open_blame_history(&commit_id)?;
            effects.message = Some(format!("Opened history for commit '{commit_id}'."));
            effects.skip_refresh = true;
        }
        GitOperation::ExploreWorkingCopy => {
            repository.explore_working_copy()?;
            effects.message =
                Some("Opened the working copy in the system file explorer.".to_owned());
            effects.skip_refresh = true;
        }
        GitOperation::OpenGitBash => {
            repository.open_git_bash()?;
            effects.message = Some("Started Git Bash in the repository.".to_owned());
            effects.skip_refresh = true;
        }
        GitOperation::VisualizeHistory(revision) => {
            repository.visualize_history(revision.as_deref())?;
            effects.message = Some(match revision {
                Some(branch) => format!("Opened history visualization for '{branch}'."),
                None => "Opened all-branch history visualization.".to_owned(),
            });
            effects.skip_refresh = true;
        }
        GitOperation::BlameParent {
            revision,
            path,
            line,
        } => {
            let parent = repository.blame_parent(&line)?;
            let files = repository.tree_files(&parent.commit_id)?;
            effects.message = Some(format!(
                "Loaded parent blame for '{}'.",
                parent.path.display()
            ));
            effects.parent_blame = Some(ParentBlameResult {
                revision,
                path,
                line_number: line.line_number,
                parent,
                files,
            });
            effects.skip_refresh = true;
        }
        GitOperation::ShowConflictBase(path) => {
            let Some(bytes) = repository.conflict_base_contents(&path)? else {
                return Err(io::Error::new(
                    io::ErrorKind::NotFound,
                    "this conflict has no base version (it may be an add/add conflict)",
                ));
            };
            let text = if bytes.contains(&0) {
                format!(
                    "Binary base version ({}) bytes; text preview unavailable.",
                    bytes.len()
                )
            } else {
                String::from_utf8(bytes).unwrap_or_else(|bytes| {
                    format!(
                        "Non-UTF-8 base version ({} bytes); text preview unavailable.",
                        bytes.as_bytes().len()
                    )
                })
            };
            effects.message = Some(format!("Loaded base version for '{}'.", path.display()));
            effects.conflict_base_preview = Some((path, text));
            effects.skip_refresh = true;
        }
        GitOperation::BlameFile { revision, file } => {
            let bytes = repository.blob_contents(&file.object_id)?;
            if bytes.contains(&0) || std::str::from_utf8(&bytes).is_err() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "Blame is available only for UTF-8 text files without NUL bytes.",
                ));
            }
            let lines = repository.blame_file(&file.commit_id, &file.path)?;
            effects.message = Some(format!("Loaded blame for '{}'.", file.path.display()));
            effects.blob_preview = Some((revision, file.path, FilePreview::Blame(lines)));
            effects.skip_refresh = true;
        }
        GitOperation::LoadSubmoduleStatus(path) => {
            let nested = repository.open_submodule(&path)?;
            effects.submodule_status = Some((path, nested.status()?));
            effects.skip_refresh = true;
        }
        GitOperation::LoadTree(revision) => {
            let files = repository.tree_files(&revision)?;
            effects.message = Some(format!("Loaded committed files at '{revision}'."));
            effects.tree_files = Some((revision, files));
            effects.skip_refresh = true;
        }
        GitOperation::LoadWorkingTree => {
            let files = repository.working_tree_files()?;
            effects.message = Some("Loaded working-tree files.".to_owned());
            effects.working_tree_files = Some(files);
            effects.skip_refresh = true;
        }
        GitOperation::PreviewBlob { revision, file } => {
            let bytes = repository.blob_contents(&file.object_id)?;
            let size = bytes.len();
            let text = if bytes.contains(&0) {
                format!("Binary file ({size} bytes); text preview is unavailable.")
            } else {
                String::from_utf8(bytes).unwrap_or_else(|_| {
                    format!("Non-UTF-8 file ({size} bytes); text preview is unavailable.")
                })
            };
            effects.blob_preview = Some((revision, file.path, FilePreview::Contents(text)));
            effects.skip_refresh = true;
        }
        GitOperation::PreviewWorkingFile(path) => {
            let bytes = repository.working_tree_file_contents(&path)?;
            let size = bytes.len();
            let text = if bytes.contains(&0) {
                format!("Binary file ({size} bytes); text preview is unavailable.")
            } else {
                String::from_utf8(bytes).unwrap_or_else(|_| {
                    format!("Non-UTF-8 file ({size} bytes); text preview is unavailable.")
                })
            };
            effects.working_tree_preview = Some((path, FilePreview::Contents(text)));
            effects.skip_refresh = true;
        }
        GitOperation::LoadRemoteTags(remote) => {
            let tags = repository.remote_tags(&remote, cancellation)?;
            effects.message = Some(format!("Loaded tags from '{remote}'."));
            effects.remote_tags = Some((remote, tags));
            effects.skip_refresh = true;
        }
        GitOperation::PushTag { remote, name } => {
            repository.push_tag(&remote, &name, cancellation)?;
            effects.message = Some(format!("Pushed tag '{name}' to '{remote}'."));
            effects.invalidate_remote_tags = Some(remote);
        }
        GitOperation::DeleteRemoteTag { remote, name } => {
            repository.delete_remote_tag(&remote, &name, cancellation)?;
            effects.message = Some(format!("Deleted tag '{name}' from '{remote}'."));
            effects.invalidate_remote_tags = Some(remote);
        }
        GitOperation::CreateTag {
            name,
            target,
            message,
            signed,
        } => {
            if signed {
                let message = message.as_deref().ok_or_else(|| {
                    io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "signed tags require an annotation",
                    )
                })?;
                repository.create_signed_tag(&name, &target, message)?;
            } else {
                repository.create_tag(&name, &target, message.as_deref())?;
            }
            effects.message = Some(format!("Created local tag '{name}'."));
            effects.clear_tag_draft = true;
        }
        GitOperation::DeleteTag(name) => {
            repository.delete_tag(&name)?;
            effects.message = Some(format!("Deleted local tag '{name}'."));
        }
        GitOperation::SwitchBranch(branch) => {
            repository.switch_branch(&branch)?;
            effects.include_history = true;
        }
        GitOperation::CreateBranch {
            branch,
            tracking_start,
        } => {
            repository.create_and_switch_branch_from(&branch, tracking_start.as_deref())?;
            effects.include_history = true;
            effects.clear_branch_name = true;
        }
        GitOperation::MergeBranch(branch) => {
            effects.message = Some(match repository.merge_branch(&branch)? {
                MergeResult::Merged => format!("Merged '{branch}'."),
                MergeResult::Conflicts => {
                    "Merge conflicts: resolve, commit, or Abort Merge.".to_owned()
                }
            });
            effects.include_history = true;
        }
        GitOperation::DeleteBranch(branch) => {
            repository.delete_branch(&branch)?;
            effects.include_history = true;
        }
        GitOperation::ResetHard => {
            repository.reset_hard()?;
            effects.message = Some("Reset the index and working tree to HEAD.".to_owned());
            effects.include_history = true;
        }
        GitOperation::RenameBranch { old_name, new_name } => {
            repository.rename_branch(&old_name, &new_name)?;
            effects.message = Some(format!("Renamed branch '{old_name}' to '{new_name}'."));
            effects.include_history = true;
        }
        GitOperation::DeleteRemoteBranches {
            remote,
            branches,
            merged_into,
        } => {
            repository.delete_remote_branches_with_policy(
                &remote,
                &branches,
                merged_into.as_deref(),
                cancellation,
            )?;
            effects.message = Some(format!(
                "Deleted {} branch(es) from {remote}{}.",
                branches.len(),
                merged_into
                    .as_ref()
                    .map(|branch| format!(" after verifying they are merged into '{branch}'"))
                    .unwrap_or_default()
            ));
            effects.include_history = true;
        }
        GitOperation::ShowDatabaseStatistics => {
            effects.tool_output = Some((
                "Database Statistics".to_owned(),
                repository.count_objects()?,
            ));
            effects.skip_refresh = true;
        }
        GitOperation::CompressDatabase => {
            effects.tool_output = Some((
                "Database Compressed".to_owned(),
                repository.compress_database()?,
            ));
            effects.include_history = true;
        }
        GitOperation::VerifyDatabase => {
            effects.tool_output =
                Some(("Verify Database".to_owned(), repository.verify_database()?));
            effects.skip_refresh = true;
        }
        GitOperation::AbortMerge => {
            repository.abort_merge()?;
            effects.message = Some("Merge aborted.".to_owned());
        }
        GitOperation::ApplyHunk {
            path,
            hunk_index,
            unstage,
            options,
        } => {
            repository.apply_diff_hunk_with_options(&path, hunk_index, unstage, options)?;
            effects.message = Some(
                if unstage {
                    "Hunk unstaged."
                } else {
                    "Hunk staged."
                }
                .to_owned(),
            );
            effects.select_file = Some((path, unstage));
        }
        GitOperation::ApplyLine {
            path,
            change_index,
            expected_line,
            unstage,
            options,
        } => {
            repository.apply_diff_line_with_options(
                &path,
                change_index,
                &expected_line,
                unstage,
                options,
            )?;
            effects.message = Some(
                if unstage {
                    "Line unstaged."
                } else {
                    "Line staged."
                }
                .to_owned(),
            );
            effects.select_file = Some((path, unstage));
        }
        GitOperation::ApplyLines {
            path,
            changes,
            unstage,
            options,
        } => {
            repository.apply_diff_lines_with_options(&path, &changes, unstage, options)?;
            effects.message = Some(
                if unstage {
                    "Selected lines unstaged."
                } else {
                    "Selected lines staged."
                }
                .to_owned(),
            );
            effects.select_file = Some((path, unstage));
        }
        GitOperation::RevertHunk {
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
            effects.revert_undo = Some(Arc::new(undo));
            effects.message = Some("Hunk reverted.".to_owned());
            effects.select_file = Some((path, false));
        }
        GitOperation::RevertLine {
            path,
            change_index,
            expected_line,
            options,
        } => {
            let undo = repository.revert_diff_line_with_undo(
                &path,
                change_index,
                &expected_line,
                options,
            )?;
            effects.revert_undo = Some(Arc::new(undo));
            effects.message = Some("Line reverted.".to_owned());
            effects.select_file = Some((path, false));
        }
        GitOperation::RevertLines {
            path,
            changes,
            options,
        } => {
            let count = changes.len();
            let undo = repository.revert_diff_lines_with_undo(&path, &changes, options)?;
            effects.revert_undo = Some(Arc::new(undo));
            effects.message = Some(format!("{count} lines reverted."));
            effects.select_file = Some((path, false));
        }
        GitOperation::UndoRevert(undo) => {
            repository.undo_revert(&undo)?;
            effects.clear_revert_undo = true;
            effects.message = Some("Last revert undone.".to_owned());
            effects.select_file = Some((undo.path().to_path_buf(), false));
        }
        GitOperation::Stage(path) => repository.stage(path)?,
        GitOperation::StageSelected(paths) => {
            for path in paths {
                repository.stage(path)?;
            }
        }
        GitOperation::Unstage(path) => repository.unstage(path)?,
        GitOperation::UnstageSelected(paths) => {
            for path in paths {
                repository.unstage(path)?;
            }
        }
        GitOperation::StageAll => repository.stage_all()?,
        GitOperation::StageTracked => repository.stage_tracked()?,
        GitOperation::UnstageAll => repository.unstage_all()?,
        GitOperation::Discard(path) => repository.discard_worktree(path)?,
        GitOperation::DiscardSelected(paths) => {
            for path in paths {
                repository.discard_worktree(path)?;
            }
        }
        GitOperation::Commit { message, amend } => {
            repository.commit(&message, amend)?;
            let subject = message.trim().lines().next().unwrap_or("commit");
            effects.message = Some(format!(
                "{}: {subject}",
                if amend { "Amended" } else { "Committed" }
            ));
            effects.include_history = true;
            effects.clear_commit_message = true;
        }
        GitOperation::SignOff(message) => {
            let updated_message = append_signoff(&message, &repository.committer_identity()?);
            if updated_message == message {
                effects.message = Some("Sign-off already present.".to_owned());
            } else {
                effects.updated_commit_message = Some(updated_message);
                effects.message = Some("Added sign-off.".to_owned());
            }
            effects.skip_refresh = true;
        }
        GitOperation::CheckSpelling(message) => {
            let issues = repository.spellcheck_commit_message(&message)?;
            effects.message = Some(if issues.is_empty() {
                "No spelling issues found.".to_owned()
            } else {
                format!("Found {} possible spelling issue(s).", issues.len())
            });
            effects.spelling_result = Some((message, issues));
            effects.skip_refresh = true;
        }
        GitOperation::PrepareAmend => {
            effects.amend_message = Some(prepare_amend_message(repository)?);
            effects.amend_author = Some(repository.last_commit_author()?);
            effects.message = Some("Loaded the previous commit message for amend.".to_owned());
            effects.include_history = true;
        }
        GitOperation::LeaveAmend(draft) => {
            effects.updated_commit_message = Some(
                repository
                    .prepared_commit_message_after_amend(&draft)?
                    .unwrap_or(draft),
            );
            effects.amend_author = Some(None);
            effects.message = Some("Left amend mode and refreshed the commit message.".to_owned());
            effects.skip_refresh = true;
        }
        GitOperation::Fetch { remote, prune } => {
            repository.fetch_cancellable(&remote, prune, cancellation)?;
            effects.message = Some(format!("Fetched {remote}."));
        }
        GitOperation::Pull => {
            repository.pull_fast_forward_cancellable(cancellation)?;
            effects.message = Some("Pulled (fast-forward).".to_owned());
            effects.include_history = true;
        }
        GitOperation::AddRemote { name, url } => {
            repository.add_remote(&name, &url)?;
            effects.message = Some(format!("Added remote '{name}'."));
            effects.include_history = true;
            effects.close_remote_dialog = true;
        }
        GitOperation::RemoveRemote(name) => {
            repository.remove_remote(&name)?;
            effects.message = Some(format!("Removed remote '{name}'."));
            effects.include_history = true;
        }
        GitOperation::Push {
            remote,
            set_upstream,
            force_with_lease,
        } => {
            let branch = repository.push_current_branch_with_options_cancellable(
                &remote,
                set_upstream,
                force_with_lease,
                cancellation,
            )?;
            effects.message = Some(if force_with_lease {
                format!("Force-pushed '{branch}' to {remote} with lease protection.")
            } else {
                format!("Pushed '{branch}' to {remote}.")
            });
        }
        GitOperation::RunTool {
            config,
            display_name,
            command,
            filename,
            current_branch,
            args,
            revision,
        } => {
            let output = repository.run_gui_tool(
                &config,
                &command,
                &filename,
                &filename,
                &current_branch,
                &args,
                &revision,
            )?;
            effects.message = Some(if output.status.success() {
                format!("Tool completed successfully: {display_name}")
            } else {
                format!(
                    "Tool failed ({}): {display_name}",
                    output.status.code().unwrap_or(-1)
                )
            });
            if !config.no_console {
                let stdout = String::from_utf8_lossy(&output.stdout);
                let stderr = String::from_utf8_lossy(&output.stderr);
                let text = if stdout.is_empty() {
                    stderr.into_owned()
                } else if stderr.is_empty() {
                    stdout.into_owned()
                } else {
                    format!("{stdout}\n{stderr}")
                };
                effects.tool_output = Some((display_name, text));
            }
            effects.include_history = !config.no_rescan;
            effects.skip_refresh = config.no_rescan;
        }
        GitOperation::AddGuiTool { tool, global } => {
            repository.add_gui_tool(&tool, global)?;
            effects.message = Some(format!("Added Git GUI tool '{}'.", tool.name));
            effects.reload_branches = true;
            effects.skip_refresh = true;
        }
        GitOperation::RemoveGuiTool(name) => {
            repository.remove_gui_tool(&name)?;
            effects.message = Some(format!("Removed Git GUI tool '{name}'."));
            effects.reload_branches = true;
            effects.skip_refresh = true;
        }
        GitOperation::ResolveConflict {
            path,
            side,
            index_only,
        } => {
            if index_only {
                repository.resolve_submodule_conflict(&path, side)?;
            } else {
                repository.resolve_conflict(&path, side)?;
            }
            effects.message = Some(format!(
                "Resolved '{}' using {}.",
                path.display(),
                conflict_side_label(side)
            ));
            effects.select_file = Some((path, true));
        }
        GitOperation::RunMergeTool(path) => {
            repository.run_merge_tool(&path)?;
            effects.message = Some(format!(
                "Merge tool finished for '{}'. Review the result before committing.",
                path.display()
            ));
            effects.select_file = Some((path, false));
        }
    }
    Ok(effects)
}

fn conflict_side_label(side: ConflictSide) -> &'static str {
    match side {
        ConflictSide::Ours => "ours (current branch)",
        ConflictSide::Theirs => "theirs (merged branch)",
    }
}

fn load_refresh_data(
    repository: &Repository,
    include_history: bool,
) -> Result<RefreshData, String> {
    let snapshot = repository
        .snapshot_for_gui()
        .map_err(|error| error.to_string())?;
    let prepared_commit_message = if snapshot.merge_in_progress {
        Ok(snapshot.merge_message.clone())
    } else {
        repository
            .prepared_commit_message()
            .map_err(|error| error.to_string())
    };
    let full = include_history.then(|| FullRefreshData {
        ado_organization: repository
            .ado_organization()
            .and_then(|remote| match remote {
                Some(organization) => Ok(Some(organization)),
                None => read_default_ado_organization(),
            })
            .map_err(|error| error.to_string()),
        ado_repository_web_url: repository
            .ado_repository_web_url()
            .map_err(|error| error.to_string()),
        head_commit_id: repository
            .head_commit_id()
            .map_err(|error| error.to_string()),
        remotes: repository.remotes().map_err(|error| error.to_string()),
    });
    Ok(RefreshData {
        snapshot,
        prepared_commit_message,
        full,
    })
}

fn resolve_gui_tools(
    repository: &Repository,
    branches: &[String],
) -> io::Result<(Vec<ResolvedGuiTool>, Option<String>)> {
    let base_branch = repository.base_branch_among(branches)?;
    let tools = repository
        .gui_tools()?
        .into_iter()
        .filter_map(|config| {
            if (config.name.contains("@BASE@") || config.command.contains("@BASE@"))
                && base_branch.is_none()
            {
                return None;
            }
            let base = base_branch.as_deref().unwrap_or("");
            Some(ResolvedGuiTool {
                display_name: config.name.replace("@BASE@", base),
                command: config.command.replace("@BASE@", base),
                config,
            })
        })
        .collect();
    Ok((tools, base_branch))
}

fn gui_tool_menu(tools: &[ResolvedGuiTool]) -> GuiToolMenuNode {
    let mut root = GuiToolMenuNode::default();
    for (index, tool) in tools.iter().enumerate() {
        let mut node = &mut root;
        let parts: Vec<_> = tool.display_name.split('/').collect();
        for part in &parts[..parts.len().saturating_sub(1)] {
            node = node.children.entry((*part).to_owned()).or_default();
        }
        node.children
            .entry(parts.last().copied().unwrap_or_default().to_owned())
            .or_default()
            .tool_index = Some(index);
    }
    root
}

fn render_gui_tool_menu(
    ui: &mut egui::Ui,
    node: &GuiToolMenuNode,
    tools: &[ResolvedGuiTool],
    has_file: bool,
    actions: &mut Vec<Action>,
) {
    for (label, child) in &node.children {
        if child.children.is_empty() {
            if let Some(index) = child.tool_index {
                let tool = &tools[index];
                let response = ui
                    .add_enabled(
                        !tool.config.needs_file || has_file,
                        egui::Button::new(label),
                    )
                    .on_hover_text(&tool.command);
                if response.clicked() {
                    actions.push(Action::RunTool(tool.config.name.clone()));
                }
            }
        } else {
            ui.menu_button(label, |ui| {
                if let Some(index) = child.tool_index {
                    let tool = &tools[index];
                    if ui
                        .add_enabled(
                            !tool.config.needs_file || has_file,
                            egui::Button::new(label),
                        )
                        .clicked()
                    {
                        actions.push(Action::RunTool(tool.config.name.clone()));
                        ui.close();
                    }
                    ui.separator();
                }
                render_gui_tool_menu(ui, child, tools, has_file, actions);
            });
        }
    }
}

/// Prefers the remote of the upstream branch, then `origin`, then the first remote.
fn default_remote(remotes: &[String], upstream: Option<&UpstreamStatus>) -> String {
    upstream
        .and_then(|upstream| {
            remotes
                .iter()
                .filter(|remote| upstream.name.starts_with(&format!("{remote}/")))
                .max_by_key(|remote| remote.len())
        })
        .or_else(|| remotes.iter().find(|remote| *remote == "origin"))
        .or_else(|| remotes.first())
        .cloned()
        .unwrap_or_default()
}

fn upstream_summary(upstream: Option<&UpstreamStatus>) -> String {
    match upstream {
        None => "No upstream branch".to_owned(),
        Some(upstream) if upstream.gone => format!("Upstream {} is gone", upstream.name),
        Some(upstream) if upstream.ahead == 0 && upstream.behind == 0 => {
            format!("Up to date with {}", upstream.name)
        }
        Some(upstream) => format!(
            "{}: {} ahead, {} behind",
            upstream.name, upstream.ahead, upstream.behind
        ),
    }
}

fn nonempty_option(value: &str) -> Option<String> {
    let value = value.trim();
    (!value.is_empty()).then(|| value.to_owned())
}

fn run_git_operation(
    repository: Repository,
    operation: GitOperation,
    cancellation: CancellationToken,
) -> OperationOutcome {
    match perform_git_operation(&repository, operation, &cancellation) {
        Ok(effects) => {
            let refresh = (!effects.skip_refresh)
                .then(|| load_refresh_data(&repository, effects.include_history));
            OperationOutcome::Completed { effects, refresh }
        }
        Err(error) if error.kind() == io::ErrorKind::Interrupted && cancellation.is_cancelled() => {
            OperationOutcome::Cancelled {
                refresh: load_refresh_data(&repository, true),
            }
        }
        Err(error) => OperationOutcome::Failed(error.to_string()),
    }
}

#[derive(Default)]
struct RemoteDraft {
    name: String,
    url: String,
}

struct TagDraft {
    name: String,
    target: String,
    annotated: bool,
    signed: bool,
    message: String,
    selected: String,
    remote: String,
    remote_tags: Option<Vec<String>>,
    selected_remote_tag: String,
}

impl Default for TagDraft {
    fn default() -> Self {
        Self {
            name: String::new(),
            target: "HEAD".to_owned(),
            annotated: false,
            signed: false,
            message: String::new(),
            selected: String::new(),
            remote: String::new(),
            remote_tags: None,
            selected_remote_tag: String::new(),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum FileBrowserSource {
    #[default]
    Committed,
    WorkingTree,
}

struct FileBrowser {
    source: FileBrowserSource,
    revision: String,
    filter: String,
    files: Option<Vec<TreeFile>>,
    working_files: Option<Vec<PathBuf>>,
    preview: Option<(PathBuf, FilePreview)>,
    blame_history: Vec<BlameHistoryEntry>,
    blame_scroll_to: Option<usize>,
}

struct BlameHistoryEntry {
    revision: String,
    files: Option<Vec<TreeFile>>,
    preview: Option<(PathBuf, FilePreview)>,
    line_number: usize,
}

#[derive(Debug)]
struct ParentBlameResult {
    revision: String,
    path: PathBuf,
    line_number: usize,
    parent: ParentBlame,
    files: Vec<TreeFile>,
}

#[derive(Debug)]
struct BlameHistoryPreview {
    commit_id: String,
    radius: u16,
    commits: Vec<CommitSummary>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum FilePreview {
    Contents(String),
    Blame(Vec<BlameLine>),
}

struct RepoTab {
    repository: Repository,
    head: String,
    branches: Vec<String>,
    remote_branches: Vec<String>,
    tags: Vec<String>,
    tag_draft: Option<TagDraft>,
    file_browser: Option<FileBrowser>,
    conflict_base_preview: Option<(PathBuf, String)>,
    blame_commit_preview: Option<(String, String)>,
    blame_history_preview: Option<BlameHistoryPreview>,
    unmerged_revisions: Vec<String>,
    branches_receiver: Option<Receiver<Result<BranchData, String>>>,
    gui_tools: Vec<ResolvedGuiTool>,
    base_branch: Option<String>,
    selected_branch: String,
    commits: Vec<CommitSummary>,
    commits_receiver: Option<Receiver<Result<Vec<CommitSummary>, String>>>,
    worktrees: Vec<WorktreeInfo>,
    worktrees_state: WorktreesState,
    worktrees_receiver: Option<Receiver<Result<Vec<WorktreeInfo>, String>>>,
    worktrees_expanded: bool,
    show_history: bool,
    story_override: Option<String>,
    story_id_input: String,
    story_id: Option<String>,
    ado_organization: Option<String>,
    ado_repository_web_url: Option<String>,
    head_commit_id: Option<String>,
    amend_author: Option<String>,
    story_details: StoryDetailsState,
    story_details_receiver: Option<Receiver<Result<StoryDetails, String>>>,
    show_story_details: bool,
    statuses: Vec<FileStatus>,
    expanded_submodules: HashMap<PathBuf, Vec<FileStatus>>,
    loading_submodules: Vec<PathBuf>,
    show_untracked: bool,
    autosize_file_lists: bool,
    file_column_content_width: Option<f32>,
    file_column_pinned: bool,
    file_list_split_counts: Option<(usize, usize)>,
    file_list_split_pinned: bool,
    file_list_focus: Option<bool>,
    stage_untracked: StageUntrackedPolicy,
    merge_in_progress: bool,
    selection: Option<Selection>,
    selected_files: HashSet<(PathBuf, bool)>,
    selection_anchor: Option<(PathBuf, bool)>,
    selected_hunk: usize,
    selected_change: usize,
    selected_change_range: Option<(usize, usize)>,
    selected_change_anchor: Option<usize>,
    scroll_to_selected_change: bool,
    diff: String,
    diff_uses_textconv: bool,
    diff_legacy_encoding: Option<&'static str>,
    file_encoding_overrides: HashMap<PathBuf, String>,
    spelling_result: Option<(String, Vec<SpellCheckIssue>)>,
    diff_revision: u64,
    diff_receiver: Option<Receiver<Result<DiffData, String>>>,
    search: DiffSearch,
    search_open: bool,
    diff_context_lines: u8,
    diff_whole_file: bool,
    ignore_whitespace: bool,
    tab_size: u8,
    commit_message_width: u8,
    commit_comment_prefix: String,
    commit_message: String,
    last_revert: Option<Arc<RevertUndo>>,
    amend: bool,
    new_commit_draft: Option<String>,
    branch_name: String,
    rename_branch_name: String,
    selected_remote_branches: HashSet<String>,
    delete_remote_merge_check: bool,
    delete_remote_merged_into: Option<String>,
    match_tracking_branch: bool,
    status_message: String,
    confirmation: Option<Confirmation>,
    operation_receiver: Option<Receiver<OperationOutcome>>,
    operation_cancellation: Option<CancellationToken>,
    refresh_pending: bool,
    refreshes_started: u64,
    tool_output: Option<(String, String)>,
    tool_dialog: Option<ToolDialog>,
    remotes: Vec<String>,
    selected_remote: String,
    remote_draft: Option<RemoteDraft>,
    prune_on_fetch: bool,
    upstream: Option<UpstreamStatus>,
    prefilled_commit_message: Option<String>,
}

struct GitGuiApp {
    tabs: Vec<RepoTab>,
    active_tab: usize,
    window_title: String,
    window_focused: Option<bool>,
    window_was_focused: bool,
    tab_grouping: TabGrouping,
    open_path: String,
    open_error: String,
    session_file: Option<PathBuf>,
    recent_repositories: Vec<String>,
    recent_repository_limit: usize,
    show_untracked: bool,
    autosize_file_lists: bool,
    stage_untracked: StageUntrackedPolicy,
    diff_context_lines: u8,
    diff_whole_file: bool,
    textconv_enabled: bool,
    chooser: Option<RepositoryChooser>,
    options: Option<OptionsDialog>,
    citool_mode: bool,
    citool_result: Option<Arc<AtomicBool>>,
    automation: Option<egui_automation::Automation>,
    rescan_counts: RescanCounts,
}

/// Counts rescan requests by trigger so automation can tell them apart.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize)]
struct RescanCounts {
    shortcut: u64,
    shortcut_all: u64,
    menu_all: u64,
    window_focus: u64,
}

#[derive(Serialize)]
struct AutomationAppState<'a> {
    active_tab: usize,
    rescans: RescanCounts,
    tabs: Vec<AutomationTabState<'a>>,
}

#[derive(Serialize)]
struct AutomationTabState<'a> {
    root: String,
    head: &'a str,
    staged: usize,
    unstaged: usize,
    operation_running: bool,
    refreshes_started: u64,
    status_message: &'a str,
    commit_message: &'a str,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum MainShortcut {
    Commit,
    SignOff,
    ToggleSelectedFile,
    UnstageSelectedFile,
    StageChangedFiles,
    RevertSelectedFile,
    ToggleAmend,
    ShowLessContext,
    ShowMoreContext,
    NextTab,
    PreviousTab,
    Rescan,
    RescanAll,
}

fn main_shortcut(input: &egui::InputState) -> Option<MainShortcut> {
    if input.modifiers.ctrl {
        if input.key_pressed(egui::Key::Tab) {
            return Some(if input.modifiers.shift {
                MainShortcut::PreviousTab
            } else {
                MainShortcut::NextTab
            });
        }
        if input.key_pressed(egui::Key::Enter) {
            return Some(MainShortcut::Commit);
        }
        if input.key_pressed(egui::Key::S) {
            return Some(MainShortcut::SignOff);
        }
        if input.key_pressed(egui::Key::T) {
            return Some(MainShortcut::ToggleSelectedFile);
        }
        if input.key_pressed(egui::Key::U) {
            return Some(MainShortcut::UnstageSelectedFile);
        }
        if input.key_pressed(egui::Key::I) {
            return Some(MainShortcut::StageChangedFiles);
        }
        if input.key_pressed(egui::Key::J) {
            return Some(MainShortcut::RevertSelectedFile);
        }
        if input.key_pressed(egui::Key::E) {
            return Some(MainShortcut::ToggleAmend);
        }
        if input.key_pressed(egui::Key::Minus) {
            return Some(MainShortcut::ShowLessContext);
        }
        if input.key_pressed(egui::Key::Equals) || input.key_pressed(egui::Key::Plus) {
            return Some(MainShortcut::ShowMoreContext);
        }
        if input.key_pressed(egui::Key::R) {
            return Some(MainShortcut::Rescan);
        }
    }
    if input.key_pressed(egui::Key::F5) {
        return Some(if input.modifiers.shift {
            MainShortcut::RescanAll
        } else {
            MainShortcut::Rescan
        });
    }
    None
}

struct OptionsDialog {
    max_recent_repositories: Option<usize>,
    restore_tabs: Option<bool>,
    show_untracked: Option<bool>,
    autosize_file_lists: Option<bool>,
    stage_untracked: Option<StageUntrackedPolicy>,
    diff_context_lines: Option<u8>,
    diff_whole_file: Option<bool>,
    textconv_enabled: Option<bool>,
    warn_detached_commit: Option<bool>,
    prune_during_fetch: Option<bool>,
    match_tracking_branch: Option<bool>,
    trust_modification_time: Option<bool>,
    fast_copy_blame: Option<bool>,
    copy_blame_threshold: Option<u8>,
    blame_history_context: Option<u16>,
    tab_size: Option<u8>,
    merge_summary: Option<bool>,
    merge_verbosity: Option<u8>,
    merge_diffstat: Option<bool>,
    merge_tool: Option<String>,
    diff_options: Option<String>,
    commit_message_width: Option<u8>,
    new_branch_template: Option<String>,
    browser_command: Option<String>,
    user_name: Option<String>,
    user_email: Option<String>,
    spelling_dictionary: Option<String>,
    ui_font: Option<ConfiguredFont>,
    diff_font: Option<ConfiguredFont>,
    repository_root: Option<PathBuf>,
    repository_options: Option<RepositoryOptions>,
    repository_spelling_dictionary: Option<String>,
    repository_merge_tool: Option<String>,
    repository_diff_options: Option<String>,
    repository_new_branch_template: Option<String>,
    repository_browser_command: Option<String>,
    repository_user_name: Option<String>,
    repository_user_email: Option<String>,
    receiver: Option<Receiver<Result<OptionsData, String>>>,
    saving: bool,
    error: String,
}

struct OptionsData {
    global: GlobalOptions,
    repository_options: Option<RepositoryOptions>,
    repository_spelling_dictionary: Option<String>,
    repository_merge_tool: Option<String>,
    repository_diff_options: Option<String>,
    repository_new_branch_template: Option<String>,
    repository_browser_command: Option<String>,
    repository_user_name: Option<String>,
    repository_user_email: Option<String>,
}

struct RepositoryChooser {
    recent: Vec<String>,
    selected: Vec<bool>,
    path: String,
    create_path: String,
    clone_source: String,
    clone_path: String,
    clone_recursive: bool,
    clone_mode: CloneMode,
    error: String,
    recent_receiver: Option<Receiver<Result<GlobalRecentRepositories, String>>>,
    open_receiver: Option<Receiver<Vec<(PathBuf, io::Result<Repository>)>>>,
    clone_cancellation: Option<CancellationToken>,
    folder_receiver: Option<Receiver<(ChooserFolder, Option<PathBuf>)>>,
}

#[derive(Clone, Copy)]
enum ChooserFolder {
    Open,
    Create,
    CloneSource,
    CloneDestination,
}

enum ChooserOperation {
    Open(Vec<PathBuf>),
    Create(PathBuf),
    Clone {
        source: String,
        path: PathBuf,
        mode: CloneMode,
        recursive: bool,
        cancellation: CancellationToken,
    },
}

fn run_chooser_operation(operation: ChooserOperation) -> Vec<(PathBuf, io::Result<Repository>)> {
    match operation {
        ChooserOperation::Open(paths) => paths
            .into_iter()
            .map(|path| {
                let result = Repository::open(&path);
                (path, result)
            })
            .collect(),
        ChooserOperation::Create(path) => {
            let result = Repository::create(&path);
            vec![(path, result)]
        }
        ChooserOperation::Clone {
            source,
            path,
            mode,
            recursive,
            cancellation,
        } => {
            let result = Repository::clone_from(&source, &path, mode, recursive, &cancellation)
                .map_err(|error| {
                    if error.kind() == io::ErrorKind::Interrupted && cancellation.is_cancelled() {
                        io::Error::new(
                            io::ErrorKind::Interrupted,
                            "Clone cancelled. Check the destination for files before retrying.",
                        )
                    } else {
                        error
                    }
                });
            vec![(path, result)]
        }
    }
}

struct GlobalRecentRepositories {
    paths: Vec<String>,
    limit: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StageUntrackedPolicy {
    Yes,
    No,
    Ask,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct RepositoryOptions {
    show_untracked: bool,
    autosize_file_lists: bool,
    stage_untracked: StageUntrackedPolicy,
    diff_context_lines: u8,
    diff_whole_file: bool,
    textconv_enabled: bool,
    warn_detached_commit: bool,
    prune_during_fetch: bool,
    match_tracking_branch: bool,
    trust_modification_time: bool,
    fast_copy_blame: bool,
    copy_blame_threshold: u8,
    blame_history_context: u16,
    tab_size: u8,
    merge_summary: bool,
    merge_verbosity: u8,
    merge_diffstat: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ConfiguredFont {
    family: String,
    size: u8,
}

impl ConfiguredFont {
    fn ui_default() -> Self {
        Self {
            family: "Segoe UI".to_owned(),
            size: 12,
        }
    }

    fn diff_default() -> Self {
        Self {
            family: "Consolas".to_owned(),
            size: 12,
        }
    }

    fn parse(specification: &str, fallback: Self) -> io::Result<Self> {
        if specification.trim().is_empty() {
            return Ok(fallback);
        }
        let arguments = parse_tcl_font_arguments(specification).map_err(|error| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("Invalid font specification: {error}"),
            )
        })?;
        let mut family = None;
        let mut size = None;
        let mut arguments = arguments.into_iter();
        while let Some(option) = arguments.next() {
            match option.as_str() {
                "-family" => {
                    family = arguments.next();
                }
                "-size" => {
                    let value = arguments.next().ok_or_else(|| {
                        io::Error::new(
                            io::ErrorKind::InvalidData,
                            "Font specification is missing a size",
                        )
                    })?;
                    let parsed = value.parse::<i16>().map_err(|error| {
                        io::Error::new(
                            io::ErrorKind::InvalidData,
                            format!("Invalid font size '{value}': {error}"),
                        )
                    })?;
                    size = Some(u8::try_from(parsed.unsigned_abs()).map_err(|_| {
                        io::Error::new(
                            io::ErrorKind::InvalidData,
                            format!("Invalid font size '{value}'"),
                        )
                    })?);
                }
                _ => {
                    if option.starts_with('-') {
                        arguments.next();
                    }
                }
            }
        }
        let family = family.unwrap_or(fallback.family);
        let size = size.unwrap_or(fallback.size);
        if family.trim().is_empty() || !(6..=48).contains(&size) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Font family must be non-empty and size must be between 6 and 48",
            ));
        }
        Ok(Self { family, size })
    }

    fn git_config_value(&self) -> String {
        format!(
            "-family \"{}\" -size {} -weight normal -slant roman -underline 0 -overstrike 0",
            self.family.replace('\\', r"\\").replace('"', r#"\""#),
            self.size
        )
    }

    fn egui_family(&self, monospace: bool) -> egui::FontFamily {
        #[cfg(windows)]
        {
            let _ = monospace;
            egui::FontFamily::Name(self.family.clone().into())
        }
        #[cfg(not(windows))]
        {
            if monospace {
                egui::FontFamily::Monospace
            } else {
                egui::FontFamily::Proportional
            }
        }
    }
}

fn parse_tcl_font_arguments(value: &str) -> io::Result<Vec<String>> {
    let mut arguments = Vec::new();
    let mut current = String::new();
    let mut quote = false;
    let mut brace_depth = 0usize;
    let mut escaped = false;
    let mut active = false;
    for character in value.chars() {
        if escaped {
            current.push(character);
            escaped = false;
            active = true;
        } else if character == '\\' {
            escaped = true;
            active = true;
        } else if quote {
            if character == '"' {
                quote = false;
            } else {
                current.push(character);
            }
            active = true;
        } else if brace_depth > 0 {
            match character {
                '{' => {
                    brace_depth += 1;
                    current.push(character);
                }
                '}' => {
                    brace_depth -= 1;
                    if brace_depth > 0 {
                        current.push(character);
                    }
                }
                _ => current.push(character),
            }
            active = true;
        } else {
            match character {
                '"' => {
                    quote = true;
                    active = true;
                }
                '{' => {
                    brace_depth = 1;
                    active = true;
                }
                whitespace if whitespace.is_whitespace() => {
                    if active {
                        arguments.push(std::mem::take(&mut current));
                        active = false;
                    }
                }
                _ => {
                    current.push(character);
                    active = true;
                }
            }
        }
    }
    if escaped || quote || brace_depth > 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "font specification contains an incomplete quote, brace, or escape",
        ));
    }
    if active {
        arguments.push(current);
    }
    Ok(arguments)
}

#[derive(Clone)]
struct GlobalOptions {
    max_recent_repositories: usize,
    restore_tabs: bool,
    show_untracked: bool,
    autosize_file_lists: bool,
    stage_untracked: StageUntrackedPolicy,
    diff_context_lines: u8,
    diff_whole_file: bool,
    textconv_enabled: bool,
    warn_detached_commit: bool,
    prune_during_fetch: bool,
    match_tracking_branch: bool,
    trust_modification_time: bool,
    fast_copy_blame: bool,
    copy_blame_threshold: u8,
    blame_history_context: u16,
    tab_size: u8,
    merge_summary: bool,
    merge_verbosity: u8,
    merge_diffstat: bool,
    merge_tool: String,
    diff_options: String,
    commit_message_width: u8,
    new_branch_template: String,
    browser_command: String,
    user_name: String,
    user_email: String,
    spelling_dictionary: String,
    ui_font: ConfiguredFont,
    diff_font: ConfiguredFont,
}

impl Default for GlobalOptions {
    fn default() -> Self {
        Self {
            max_recent_repositories: 10,
            restore_tabs: true,
            show_untracked: true,
            autosize_file_lists: true,
            stage_untracked: StageUntrackedPolicy::Ask,
            diff_context_lines: 3,
            diff_whole_file: false,
            textconv_enabled: true,
            warn_detached_commit: true,
            prune_during_fetch: false,
            match_tracking_branch: false,
            trust_modification_time: false,
            fast_copy_blame: false,
            copy_blame_threshold: 40,
            blame_history_context: 7,
            tab_size: 8,
            merge_summary: false,
            merge_verbosity: 2,
            merge_diffstat: true,
            merge_tool: String::new(),
            diff_options: String::new(),
            commit_message_width: 75,
            new_branch_template: String::new(),
            browser_command: String::new(),
            user_name: String::new(),
            user_email: String::new(),
            spelling_dictionary: String::new(),
            ui_font: ConfiguredFont::ui_default(),
            diff_font: ConfiguredFont::diff_default(),
        }
    }
}

fn restore_options_defaults(dialog: &mut OptionsDialog) {
    let defaults = GlobalOptions::default();
    dialog.max_recent_repositories = Some(defaults.max_recent_repositories);
    dialog.restore_tabs = Some(defaults.restore_tabs);
    dialog.show_untracked = Some(defaults.show_untracked);
    dialog.autosize_file_lists = Some(defaults.autosize_file_lists);
    dialog.stage_untracked = Some(defaults.stage_untracked);
    dialog.diff_context_lines = Some(defaults.diff_context_lines);
    dialog.diff_whole_file = Some(defaults.diff_whole_file);
    dialog.textconv_enabled = Some(defaults.textconv_enabled);
    dialog.warn_detached_commit = Some(defaults.warn_detached_commit);
    dialog.prune_during_fetch = Some(defaults.prune_during_fetch);
    dialog.match_tracking_branch = Some(defaults.match_tracking_branch);
    dialog.trust_modification_time = Some(defaults.trust_modification_time);
    dialog.fast_copy_blame = Some(defaults.fast_copy_blame);
    dialog.copy_blame_threshold = Some(defaults.copy_blame_threshold);
    dialog.blame_history_context = Some(defaults.blame_history_context);
    dialog.tab_size = Some(defaults.tab_size);
    dialog.merge_summary = Some(defaults.merge_summary);
    dialog.merge_verbosity = Some(defaults.merge_verbosity);
    dialog.merge_diffstat = Some(defaults.merge_diffstat);
    dialog.merge_tool = Some(defaults.merge_tool);
    dialog.diff_options = Some(defaults.diff_options);
    dialog.commit_message_width = Some(defaults.commit_message_width);
    dialog.new_branch_template = Some(defaults.new_branch_template);
    dialog.browser_command = Some(defaults.browser_command);
    dialog.user_name = Some(defaults.user_name);
    dialog.user_email = Some(defaults.user_email);
    dialog.spelling_dictionary = Some(defaults.spelling_dictionary);
    dialog.ui_font = Some(defaults.ui_font);
    dialog.diff_font = Some(defaults.diff_font);
    dialog
        .repository_spelling_dictionary
        .as_mut()
        .map(|value| value.clear());
    dialog
        .repository_merge_tool
        .as_mut()
        .map(|value| value.clear());
    dialog
        .repository_diff_options
        .as_mut()
        .map(|value| value.clear());
    dialog
        .repository_new_branch_template
        .as_mut()
        .map(|value| value.clear());
    dialog
        .repository_browser_command
        .as_mut()
        .map(|value| value.clear());
    dialog
        .repository_user_name
        .as_mut()
        .map(|value| value.clear());
    dialog
        .repository_user_email
        .as_mut()
        .map(|value| value.clear());
    if let Some(repository) = &mut dialog.repository_options {
        *repository = RepositoryOptions {
            show_untracked: defaults.show_untracked,
            autosize_file_lists: defaults.autosize_file_lists,
            stage_untracked: defaults.stage_untracked,
            diff_context_lines: defaults.diff_context_lines,
            diff_whole_file: defaults.diff_whole_file,
            textconv_enabled: defaults.textconv_enabled,
            warn_detached_commit: defaults.warn_detached_commit,
            prune_during_fetch: defaults.prune_during_fetch,
            match_tracking_branch: defaults.match_tracking_branch,
            trust_modification_time: defaults.trust_modification_time,
            fast_copy_blame: defaults.fast_copy_blame,
            copy_blame_threshold: defaults.copy_blame_threshold,
            blame_history_context: defaults.blame_history_context,
            tab_size: defaults.tab_size,
            merge_summary: defaults.merge_summary,
            merge_verbosity: defaults.merge_verbosity,
            merge_diffstat: defaults.merge_diffstat,
        };
    }
    dialog.error.clear();
}

fn snapshot_options(dialog: &OptionsDialog) -> Option<GlobalOptions> {
    Some(GlobalOptions {
        max_recent_repositories: dialog.max_recent_repositories?,
        restore_tabs: dialog.restore_tabs?,
        show_untracked: dialog.show_untracked?,
        autosize_file_lists: dialog.autosize_file_lists?,
        stage_untracked: dialog.stage_untracked?,
        diff_context_lines: dialog.diff_context_lines?,
        diff_whole_file: dialog.diff_whole_file?,
        textconv_enabled: dialog.textconv_enabled?,
        warn_detached_commit: dialog.warn_detached_commit?,
        prune_during_fetch: dialog.prune_during_fetch?,
        match_tracking_branch: dialog.match_tracking_branch?,
        trust_modification_time: dialog.trust_modification_time?,
        fast_copy_blame: dialog.fast_copy_blame?,
        copy_blame_threshold: dialog.copy_blame_threshold?,
        blame_history_context: dialog.blame_history_context?,
        tab_size: dialog.tab_size?,
        merge_summary: dialog.merge_summary?,
        merge_verbosity: dialog.merge_verbosity?,
        merge_diffstat: dialog.merge_diffstat?,
        merge_tool: dialog.merge_tool.clone()?,
        diff_options: dialog.diff_options.clone()?,
        commit_message_width: dialog.commit_message_width?,
        new_branch_template: dialog.new_branch_template.clone()?,
        browser_command: dialog.browser_command.clone()?,
        user_name: dialog.user_name.clone()?,
        user_email: dialog.user_email.clone()?,
        spelling_dictionary: dialog.spelling_dictionary.clone()?,
        ui_font: dialog.ui_font.clone()?,
        diff_font: dialog.diff_font.clone()?,
    })
}

fn system_font_families() -> Vec<String> {
    let mut collection = fontique::Collection::new(fontique::CollectionOptions {
        shared: false,
        system_fonts: true,
    });
    let mut families: Vec<String> = collection
        .family_names()
        .filter(|name| !name.trim().is_empty())
        .map(str::to_owned)
        .collect();
    families.sort_by_key(|name| name.to_ascii_lowercase());
    families.dedup_by(|left, right| left.eq_ignore_ascii_case(right));
    families
}

fn show_font_options(ui: &mut egui::Ui, label: &str, font: &mut ConfiguredFont) {
    let families_id = egui::Id::unique("system-font-families");
    let families = ui.memory_mut(|memory| {
        memory
            .data
            .get_temp::<Vec<String>>(families_id)
            .unwrap_or_else(|| {
                let families = system_font_families();
                memory.data.insert_temp(families_id, families.clone());
                families
            })
    });
    ui.horizontal(|ui| {
        ui.label(label);
        egui::ComboBox::from_id_salt(label)
            .selected_text(&font.family)
            .width(150.0)
            .show_ui(ui, |ui| {
                for family in &families {
                    ui.selectable_value(&mut font.family, family.clone(), family);
                }
            });
        ui.add(
            egui::DragValue::new(&mut font.size)
                .range(6..=48)
                .suffix(" pt"),
        );
    });
}

fn show_repository_options(ui: &mut egui::Ui, options: &mut RepositoryOptions) {
    ui.checkbox(&mut options.show_untracked, "Show untracked files");
    ui.checkbox(&mut options.autosize_file_lists, "Autosize file lists");
    egui::ComboBox::from_id_salt("repository-stage-untracked-policy")
        .selected_text(match options.stage_untracked {
            StageUntrackedPolicy::Yes => "Yes",
            StageUntrackedPolicy::No => "No",
            StageUntrackedPolicy::Ask => "Ask",
        })
        .show_ui(ui, |ui| {
            ui.selectable_value(
                &mut options.stage_untracked,
                StageUntrackedPolicy::Yes,
                "Stage untracked files",
            );
            ui.selectable_value(
                &mut options.stage_untracked,
                StageUntrackedPolicy::No,
                "Do not stage untracked files",
            );
            ui.selectable_value(
                &mut options.stage_untracked,
                StageUntrackedPolicy::Ask,
                "Ask before staging",
            );
        });
    ui.horizontal(|ui| {
        ui.label("Diff context lines");
        ui.add(egui::DragValue::new(&mut options.diff_context_lines).range(0..=99));
    });
    ui.checkbox(
        &mut options.diff_whole_file,
        "Always show entire file in diff",
    );
    ui.checkbox(
        &mut options.textconv_enabled,
        "Use textconv for diffs and blames",
    );
    ui.checkbox(
        &mut options.warn_detached_commit,
        "Warn before committing on a detached HEAD",
    );
    ui.checkbox(
        &mut options.prune_during_fetch,
        "Prune tracking branches during fetch",
    );
    ui.checkbox(
        &mut options.match_tracking_branch,
        "Match tracking branch names",
    );
    ui.checkbox(
        &mut options.trust_modification_time,
        "Trust file modification timestamps",
    );
    ui.checkbox(
        &mut options.fast_copy_blame,
        "Blame copy detection only on changed files",
    );
    ui.horizontal(|ui| {
        ui.label("Minimum letters for blame copy");
        ui.add(egui::DragValue::new(&mut options.copy_blame_threshold).range(20..=200));
    });
    ui.horizontal(|ui| {
        ui.label("Blame history radius (days)");
        ui.add(egui::DragValue::new(&mut options.blame_history_context).range(0..=300));
    });
    ui.horizontal(|ui| {
        ui.label("Tab spacing");
        ui.add(egui::DragValue::new(&mut options.tab_size).range(1..=99));
    });
    ui.checkbox(&mut options.merge_summary, "Summarize merge commits");
    ui.horizontal(|ui| {
        ui.label("Merge verbosity");
        ui.add(egui::DragValue::new(&mut options.merge_verbosity).range(1..=5));
    });
    ui.checkbox(&mut options.merge_diffstat, "Show diffstat after merge");
    ui.label("Values matching Global remove the repository override.");
}

fn read_global_recent_repositories() -> io::Result<GlobalRecentRepositories> {
    let output = git_config_output(None, &["--global", "--null", "--get-all", "gui.recentrepo"])?;
    if !output.status.success() && output.status.code() != Some(1) {
        return Err(io::Error::other(format!(
            "Could not read recent repositories: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    let paths = output
        .stdout
        .split(|byte| *byte == 0)
        .filter(|value| !value.is_empty())
        .map(|value| String::from_utf8_lossy(value).into_owned())
        .collect();
    let limit = read_global_recent_repository_limit()?;
    Ok(GlobalRecentRepositories { paths, limit })
}

fn read_global_recent_repository_limit() -> io::Result<usize> {
    let limit_output = git_config_output(None, &["--global", "--get", "gui.maxrecentrepo"])?;
    if limit_output.status.success() {
        parse_recent_repository_limit(String::from_utf8_lossy(&limit_output.stdout).trim())
    } else if limit_output.status.code() == Some(1) {
        Ok(10)
    } else {
        Err(io::Error::other(format!(
            "Could not read recent repository limit: {}",
            String::from_utf8_lossy(&limit_output.stderr).trim()
        )))
    }
}

fn read_global_bool_setting(key: &str, default: bool) -> io::Result<bool> {
    let output = git_config_output(None, &["--global", "--type=bool", "--get", key])?;
    if output.status.success() {
        parse_config_bool(key, String::from_utf8_lossy(&output.stdout).trim())
    } else if output.status.code() == Some(1) {
        Ok(default)
    } else {
        Err(io::Error::other(format!(
            "Could not read {key}: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )))
    }
}

fn parse_config_bool(key: &str, value: &str) -> io::Result<bool> {
    match value {
        "true" => Ok(true),
        "false" => Ok(false),
        _ => Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("Unexpected {key} value '{value}'"),
        )),
    }
}

fn read_global_stage_untracked() -> io::Result<StageUntrackedPolicy> {
    let output = git_config_output(None, &["--global", "--get", "gui.stageuntracked"])?;
    if output.status.success() {
        parse_stage_untracked_policy(String::from_utf8_lossy(&output.stdout).trim())
    } else if output.status.code() == Some(1) {
        Ok(StageUntrackedPolicy::Ask)
    } else {
        Err(io::Error::other(format!(
            "Could not read gui.stageuntracked: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )))
    }
}

fn read_global_diff_context_lines() -> io::Result<u8> {
    let output = git_config_output(None, &["--global", "--get", "gui.diffcontext"])?;
    if output.status.success() {
        parse_diff_context_lines(String::from_utf8_lossy(&output.stdout).trim())
    } else if output.status.code() == Some(1) {
        Ok(3)
    } else {
        Err(io::Error::other(format!(
            "Could not read gui.diffcontext: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )))
    }
}

fn read_global_copy_blame_threshold() -> io::Result<u8> {
    let output = git_config_output(None, &["--global", "--get", "gui.copyblamethreshold"])?;
    if output.status.code() == Some(1) {
        return Ok(40);
    }

    if !output.status.success() {
        return Err(io::Error::other(format!(
            "Could not read gui.copyblamethreshold: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    let value = String::from_utf8_lossy(&output.stdout)
        .trim()
        .parse::<u8>()
        .map_err(|error| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("Invalid gui.copyblamethreshold: {error}"),
            )
        })?;
    if !(20..=200).contains(&value) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("gui.copyblamethreshold must be between 20 and 200, got {value}"),
        ));
    }
    Ok(value)
}

fn read_global_blame_history_context() -> io::Result<u16> {
    let output = git_config_output(None, &["--global", "--get", "gui.blamehistoryctx"])?;
    if output.status.code() == Some(1) {
        return Ok(7);
    }
    if !output.status.success() {
        return Err(io::Error::other(format!(
            "Could not read gui.blamehistoryctx: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    let value = String::from_utf8_lossy(&output.stdout)
        .trim()
        .parse::<u16>()
        .map_err(|error| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("Invalid gui.blamehistoryctx: {error}"),
            )
        })?;
    if value > 300 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("gui.blamehistoryctx must be between 0 and 300, got {value}"),
        ));
    }
    Ok(value)
}

fn read_global_tab_size() -> io::Result<u8> {
    let output = git_config_output(None, &["--global", "--get", "gui.tabsize"])?;
    if output.status.code() == Some(1) {
        return Ok(8);
    }

    if !output.status.success() {
        return Err(io::Error::other(format!(
            "Could not read gui.tabsize: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    let value = String::from_utf8_lossy(&output.stdout)
        .trim()
        .parse::<u8>()
        .map_err(|error| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("Invalid gui.tabsize: {error}"),
            )
        })?;
    if value == 0 || value > 99 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("gui.tabsize must be between 1 and 99, got {value}"),
        ));
    }
    Ok(value)
}

fn read_global_commit_message_width() -> io::Result<u8> {
    let output = git_config_output(None, &["--global", "--get", "gui.commitmsgwidth"])?;
    if output.status.code() == Some(1) {
        return Ok(75);
    }
    if !output.status.success() {
        return Err(io::Error::other(format!(
            "Could not read gui.commitmsgwidth: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    let value = String::from_utf8_lossy(&output.stdout)
        .trim()
        .parse::<u8>()
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    if value > 99 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("gui.commitmsgwidth must be between 0 and 99, got {value}"),
        ));
    }
    Ok(value)
}

fn read_global_merge_verbosity() -> io::Result<u8> {
    let output = git_config_output(None, &["--global", "--get", "merge.verbosity"])?;
    if output.status.code() == Some(1) {
        return Ok(2);
    }

    if !output.status.success() {
        return Err(io::Error::other(format!(
            "Could not read merge.verbosity: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    let value = String::from_utf8_lossy(&output.stdout)
        .trim()
        .parse::<u8>()
        .map_err(|error| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("Invalid merge.verbosity: {error}"),
            )
        })?;
    if !(1..=5).contains(&value) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("merge.verbosity must be between 1 and 5, got {value}"),
        ));
    }
    Ok(value)
}

fn read_merge_tool(root: Option<&Path>, global: bool) -> io::Result<String> {
    let scope = if global { "--global" } else { "--local" };
    let output = git_config_output(root, &[scope, "--null", "--get", "merge.tool"])?;
    if output.status.code() == Some(1) {
        return Ok(String::new());
    }
    if !output.status.success() {
        return Err(io::Error::other(format!(
            "Could not read merge.tool: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    let value = output.stdout.strip_suffix(b"\0").ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            "Git returned malformed merge.tool output",
        )
    })?;
    String::from_utf8(value.to_vec())
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
}

fn write_merge_tool(root: Option<&Path>, value: &str) -> io::Result<()> {
    let mut command = background_command("git");
    command.args([
        "config",
        if root.is_some() {
            "--local"
        } else {
            "--global"
        },
    ]);
    if value.trim().is_empty() && root.is_some() {
        let output = command
            .args(["--unset-all", "merge.tool"])
            .current_dir(root.expect("root checked above"))
            .output()?;
        if output.status.success() || output.status.code() == Some(5) {
            return Ok(());
        }

        return Err(io::Error::other(format!(
            "Could not remove repository merge.tool: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    command.args(["--replace-all", "merge.tool", value]);
    if let Some(root) = root {
        command.current_dir(root);
    }
    let output = command.output()?;
    if !output.status.success() {
        return Err(io::Error::other(format!(
            "Could not save merge.tool: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    Ok(())
}

fn read_scoped_string_setting(root: &Path, key: &str) -> io::Result<String> {
    let output = git_config_output(Some(root), &["--local", "--null", "--get", key])?;
    parse_optional_string_config(key, output)
}

fn read_scoped_string_setting_global(key: &str) -> io::Result<String> {
    let output = git_config_output(None, &["--global", "--null", "--get", key])?;
    parse_optional_string_config(key, output)
}

fn parse_optional_string_config(key: &str, output: std::process::Output) -> io::Result<String> {
    if output.status.code() == Some(1) {
        return Ok(String::new());
    }
    if !output.status.success() {
        return Err(io::Error::other(format!(
            "Could not read {key}: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    let value = output.stdout.strip_suffix(b"\0").ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("Git returned malformed {key} output"),
        )
    })?;
    String::from_utf8(value.to_vec())
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
}

fn read_repository_bool(root: &Path, key: &str, fallback: bool) -> io::Result<bool> {
    let output = git_config_output(Some(root), &["--type=bool", "--get", key])?;
    if output.status.code() == Some(1) {
        return Ok(fallback);
    }
    if !output.status.success() {
        return Err(io::Error::other(format!(
            "Could not read repository {key}: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    match String::from_utf8_lossy(&output.stdout).trim() {
        "true" => Ok(true),
        "false" => Ok(false),
        value => Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("Git returned an invalid {key} boolean '{value}'"),
        )),
    }
}

fn read_repository_u8(
    root: &Path,
    key: &str,
    fallback: u8,
    range: RangeInclusive<u8>,
) -> io::Result<u8> {
    let value =
        read_scoped_string_setting_effective(root, key)?.unwrap_or_else(|| fallback.to_string());
    let value = value.parse::<u8>().map_err(|error| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("Invalid {key} value '{value}': {error}"),
        )
    })?;
    if !range.contains(&value) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "{key} must be between {} and {}, got {value}",
                range.start(),
                range.end()
            ),
        ));
    }
    Ok(value)
}

fn read_repository_u16(
    root: &Path,
    key: &str,
    fallback: u16,
    range: RangeInclusive<u16>,
) -> io::Result<u16> {
    let value = read_scoped_string_setting_effective(root, key)?
        .unwrap_or_else(|| fallback.to_string())
        .parse::<u16>()
        .map_err(|error| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("Invalid {key} value: {error}"),
            )
        })?;
    if !range.contains(&value) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "{key} must be between {} and {}, got {value}",
                range.start(),
                range.end()
            ),
        ));
    }
    Ok(value)
}

fn read_scoped_string_setting_effective(root: &Path, key: &str) -> io::Result<Option<String>> {
    let output = git_config_output(Some(root), &["--null", "--get", key])?;
    if output.status.code() == Some(1) {
        return Ok(None);
    }
    if !output.status.success() {
        return Err(io::Error::other(format!(
            "Could not read repository {key}: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    let value = output.stdout.strip_suffix(b"\0").ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("Git returned malformed {key} output"),
        )
    })?;
    String::from_utf8(value.to_vec())
        .map(Some)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
}

fn write_repository_option(root: &Path, key: &str, value: &str, inherits: bool) -> io::Result<()> {
    let mut command = background_command("git");
    command.args(["config", "--local"]);
    if inherits {
        command.args(["--unset-all", key]);
    } else {
        command.args(["--replace-all", key, value]);
    }
    let output = command.current_dir(root).output()?;
    if output.status.success() || (inherits && output.status.code() == Some(5)) {
        return Ok(());
    }
    Err(io::Error::other(format!(
        "Could not save repository {key}: {}",
        String::from_utf8_lossy(&output.stderr).trim()
    )))
}

fn write_scoped_string_setting(root: Option<&Path>, key: &str, value: &str) -> io::Result<()> {
    let mut command = background_command("git");
    command.args([
        "config",
        if root.is_some() {
            "--local"
        } else {
            "--global"
        },
    ]);
    if root.is_some() && value.trim().is_empty() {
        command.args(["--unset-all", key]);
    } else {
        command.args(["--replace-all", key, value]);
    }
    if let Some(root) = root {
        command.current_dir(root);
    }
    let output = command.output()?;
    if output.status.success() || (root.is_some() && output.status.code() == Some(5)) {
        return Ok(());
    }
    Err(io::Error::other(format!(
        "Could not save {key}: {}",
        String::from_utf8_lossy(&output.stderr).trim()
    )))
}

fn read_global_spelling_dictionary() -> io::Result<String> {
    let output = git_config_output(
        None,
        &["--global", "--null", "--get", "gui.spellingdictionary"],
    )?;
    parse_spelling_dictionary_output(output)
}

fn read_repository_spelling_dictionary(root: &Path) -> io::Result<String> {
    let output = git_config_output(
        Some(root),
        &["--local", "--null", "--get", "gui.spellingdictionary"],
    )?;
    parse_spelling_dictionary_output(output)
}

fn parse_spelling_dictionary_output(output: std::process::Output) -> io::Result<String> {
    if output.status.code() == Some(1) {
        return Ok(String::new());
    }
    if !output.status.success() {
        return Err(io::Error::other(format!(
            "Could not read gui.spellingdictionary: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    let value = output.stdout.strip_suffix(b"\0").ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            "Git returned a malformed gui.spellingdictionary value",
        )
    })?;
    String::from_utf8(value.to_vec()).map_err(|error| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("gui.spellingdictionary is not UTF-8: {error}"),
        )
    })
}

fn parse_diff_context_lines(value: &str) -> io::Result<u8> {
    let context = value.parse::<u8>().map_err(|error| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("Invalid gui.diffcontext value '{value}': {error}"),
        )
    })?;
    if context > 99 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("gui.diffcontext must be between 0 and 99, got {context}"),
        ));
    }
    Ok(context)
}

fn parse_stage_untracked_policy(value: &str) -> io::Result<StageUntrackedPolicy> {
    match value.to_ascii_lowercase().as_str() {
        "yes" => Ok(StageUntrackedPolicy::Yes),
        "no" => Ok(StageUntrackedPolicy::No),
        "ask" | "" => Ok(StageUntrackedPolicy::Ask),
        _ => Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("Invalid gui.stageuntracked value '{value}'; expected yes, no, or ask"),
        )),
    }
}

fn read_global_font(key: &str, fallback: ConfiguredFont) -> io::Result<ConfiguredFont> {
    let output = git_config_output(None, &["--global", "--get", key])?;
    if output.status.code() == Some(1) {
        return Ok(fallback);
    }
    if !output.status.success() {
        return Err(io::Error::other(format!(
            "Could not read {key}: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    let value = String::from_utf8(output.stdout).map_err(|error| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("{key} is not UTF-8: {error}"),
        )
    })?;
    ConfiguredFont::parse(value.trim(), fallback)
        .map_err(|error| io::Error::new(error.kind(), format!("Could not read {key}: {error}")))
}

fn read_global_options() -> io::Result<GlobalOptions> {
    Ok(GlobalOptions {
        max_recent_repositories: read_global_recent_repository_limit()?,
        restore_tabs: read_global_bool_setting("gui.restoretabs", true)?,
        show_untracked: read_global_bool_setting("gui.displayuntracked", true)?,
        autosize_file_lists: read_global_bool_setting("gui.autosizefilelists", true)?,
        stage_untracked: read_global_stage_untracked()?,
        diff_context_lines: read_global_diff_context_lines()?,
        diff_whole_file: read_global_bool_setting("gui.diffwholefile", false)?,
        textconv_enabled: read_global_bool_setting("gui.textconv", true)?,
        warn_detached_commit: read_global_bool_setting("gui.warndetachedcommit", true)?,
        prune_during_fetch: read_global_bool_setting("gui.pruneduringfetch", false)?,
        match_tracking_branch: read_global_bool_setting("gui.matchtrackingbranch", false)?,
        trust_modification_time: read_global_bool_setting("gui.trustmtime", false)?,
        fast_copy_blame: read_global_bool_setting("gui.fastcopyblame", false)?,
        copy_blame_threshold: read_global_copy_blame_threshold()?,
        blame_history_context: read_global_blame_history_context()?,
        tab_size: read_global_tab_size()?,
        merge_summary: read_global_bool_setting("merge.summary", false)?,
        merge_verbosity: read_global_merge_verbosity()?,
        merge_diffstat: read_global_bool_setting("merge.diffstat", true)?,
        merge_tool: read_merge_tool(None, true)?,
        diff_options: read_scoped_string_setting_global("gui.diffopts")?,
        commit_message_width: read_global_commit_message_width()?,
        new_branch_template: read_scoped_string_setting_global("gui.newbranchtemplate")?,
        browser_command: read_scoped_string_setting_global("gui.browser")?,
        user_name: read_scoped_string_setting_global("user.name")?,
        user_email: read_scoped_string_setting_global("user.email")?,
        spelling_dictionary: read_global_spelling_dictionary()?,
        ui_font: read_global_font("gui.fontui", ConfiguredFont::ui_default())?,
        diff_font: read_global_font("gui.fontdiff", ConfiguredFont::diff_default())?,
    })
}

fn read_repository_options(root: &Path, global: &GlobalOptions) -> io::Result<RepositoryOptions> {
    let stage_value = read_scoped_string_setting_effective(root, "gui.stageuntracked")?
        .unwrap_or_else(|| match global.stage_untracked {
            StageUntrackedPolicy::Yes => "yes".to_owned(),
            StageUntrackedPolicy::No => "no".to_owned(),
            StageUntrackedPolicy::Ask => "ask".to_owned(),
        });
    Ok(RepositoryOptions {
        show_untracked: read_repository_bool(root, "gui.displayuntracked", global.show_untracked)?,
        autosize_file_lists: read_repository_bool(
            root,
            "gui.autosizefilelists",
            global.autosize_file_lists,
        )?,
        stage_untracked: parse_stage_untracked_policy(&stage_value)?,
        diff_context_lines: read_repository_u8(
            root,
            "gui.diffcontext",
            global.diff_context_lines,
            0..=99,
        )?,
        diff_whole_file: read_repository_bool(root, "gui.diffwholefile", global.diff_whole_file)?,
        textconv_enabled: read_repository_bool(root, "gui.textconv", global.textconv_enabled)?,
        warn_detached_commit: read_repository_bool(
            root,
            "gui.warndetachedcommit",
            global.warn_detached_commit,
        )?,
        prune_during_fetch: read_repository_bool(
            root,
            "gui.pruneduringfetch",
            global.prune_during_fetch,
        )?,
        match_tracking_branch: read_repository_bool(
            root,
            "gui.matchtrackingbranch",
            global.match_tracking_branch,
        )?,
        trust_modification_time: read_repository_bool(
            root,
            "gui.trustmtime",
            global.trust_modification_time,
        )?,
        fast_copy_blame: read_repository_bool(root, "gui.fastcopyblame", global.fast_copy_blame)?,
        copy_blame_threshold: read_repository_u8(
            root,
            "gui.copyblamethreshold",
            global.copy_blame_threshold,
            20..=200,
        )?,
        blame_history_context: read_repository_u16(
            root,
            "gui.blamehistoryctx",
            global.blame_history_context,
            0..=300,
        )?,
        tab_size: read_repository_u8(root, "gui.tabsize", global.tab_size, 1..=99)?,
        merge_summary: read_repository_bool(root, "merge.summary", global.merge_summary)?,
        merge_verbosity: read_repository_u8(
            root,
            "merge.verbosity",
            global.merge_verbosity,
            1..=5,
        )?,
        merge_diffstat: read_repository_bool(root, "merge.diffstat", global.merge_diffstat)?,
    })
}

fn write_repository_options(
    root: &Path,
    global: &GlobalOptions,
    repository: &RepositoryOptions,
) -> io::Result<()> {
    let stage = match repository.stage_untracked {
        StageUntrackedPolicy::Yes => "yes",
        StageUntrackedPolicy::No => "no",
        StageUntrackedPolicy::Ask => "ask",
    };
    for (key, value, inherits) in [
        (
            "gui.displayuntracked",
            repository.show_untracked.to_string(),
            repository.show_untracked == global.show_untracked,
        ),
        (
            "gui.autosizefilelists",
            repository.autosize_file_lists.to_string(),
            repository.autosize_file_lists == global.autosize_file_lists,
        ),
        (
            "gui.stageuntracked",
            stage.to_owned(),
            repository.stage_untracked == global.stage_untracked,
        ),
        (
            "gui.diffcontext",
            repository.diff_context_lines.to_string(),
            repository.diff_context_lines == global.diff_context_lines,
        ),
        (
            "gui.diffwholefile",
            repository.diff_whole_file.to_string(),
            repository.diff_whole_file == global.diff_whole_file,
        ),
        (
            "gui.textconv",
            repository.textconv_enabled.to_string(),
            repository.textconv_enabled == global.textconv_enabled,
        ),
        (
            "gui.warndetachedcommit",
            repository.warn_detached_commit.to_string(),
            repository.warn_detached_commit == global.warn_detached_commit,
        ),
        (
            "gui.pruneduringfetch",
            repository.prune_during_fetch.to_string(),
            repository.prune_during_fetch == global.prune_during_fetch,
        ),
        (
            "gui.matchtrackingbranch",
            repository.match_tracking_branch.to_string(),
            repository.match_tracking_branch == global.match_tracking_branch,
        ),
        (
            "gui.trustmtime",
            repository.trust_modification_time.to_string(),
            repository.trust_modification_time == global.trust_modification_time,
        ),
        (
            "gui.fastcopyblame",
            repository.fast_copy_blame.to_string(),
            repository.fast_copy_blame == global.fast_copy_blame,
        ),
        (
            "gui.copyblamethreshold",
            repository.copy_blame_threshold.to_string(),
            repository.copy_blame_threshold == global.copy_blame_threshold,
        ),
        (
            "gui.blamehistoryctx",
            repository.blame_history_context.to_string(),
            repository.blame_history_context == global.blame_history_context,
        ),
        (
            "gui.tabsize",
            repository.tab_size.to_string(),
            repository.tab_size == global.tab_size,
        ),
        (
            "merge.summary",
            repository.merge_summary.to_string(),
            repository.merge_summary == global.merge_summary,
        ),
        (
            "merge.verbosity",
            repository.merge_verbosity.to_string(),
            repository.merge_verbosity == global.merge_verbosity,
        ),
        (
            "merge.diffstat",
            repository.merge_diffstat.to_string(),
            repository.merge_diffstat == global.merge_diffstat,
        ),
    ] {
        write_repository_option(root, key, &value, inherits)?;
    }
    Ok(())
}

fn parse_recent_repository_limit(value: &str) -> io::Result<usize> {
    let limit = value.parse::<usize>().map_err(|error| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("Invalid gui.maxrecentrepo value '{value}': {error}"),
        )
    })?;
    if limit > 100 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("gui.maxrecentrepo must be between 0 and 100, got {limit}"),
        ));
    }
    Ok(limit)
}

fn write_global_recent_repository_limit(limit: usize) -> io::Result<()> {
    if limit > 100 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "recent repository limit must be between 0 and 100",
        ));
    }
    let output = git_config_output(
        None,
        &[
            "--global",
            "--replace-all",
            "gui.maxrecentrepo",
            &limit.to_string(),
        ],
    )?;
    if !output.status.success() {
        return Err(io::Error::other(format!(
            "Could not save recent repository limit: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    Ok(())
}

fn write_global_bool_setting(key: &str, value: bool) -> io::Result<()> {
    let output = git_config_output(
        None,
        &[
            "--global",
            "--replace-all",
            key,
            if value { "true" } else { "false" },
        ],
    )?;
    if !output.status.success() {
        return Err(io::Error::other(format!(
            "Could not save {key}: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    Ok(())
}

fn write_global_spelling_dictionary(value: &str) -> io::Result<()> {
    let output = git_config_output(
        None,
        &["--global", "--replace-all", "gui.spellingdictionary", value],
    )?;
    if !output.status.success() {
        return Err(io::Error::other(format!(
            "Could not save gui.spellingdictionary: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    Ok(())
}

fn write_repository_spelling_dictionary(root: &Path, value: &str) -> io::Result<()> {
    let mut command = background_command("git");
    command.args(["config", "--local"]);
    if value.trim().is_empty() {
        let output = command
            .args(["--unset-all", "gui.spellingdictionary"])
            .current_dir(root)
            .output()?;
        if output.status.success() || output.status.code() == Some(5) {
            return Ok(());
        }
        return Err(io::Error::other(format!(
            "Could not remove repository gui.spellingdictionary: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }

    let output = command
        .args(["--replace-all", "gui.spellingdictionary", value])
        .current_dir(root)
        .output()?;
    if !output.status.success() {
        return Err(io::Error::other(format!(
            "Could not save repository gui.spellingdictionary: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    Ok(())
}

fn write_global_options(options: GlobalOptions) -> io::Result<()> {
    write_global_recent_repository_limit(options.max_recent_repositories)?;
    write_global_bool_setting("gui.restoretabs", options.restore_tabs).map_err(|error| {
        io::Error::other(format!(
            "Recent repository limit was saved, but tab-restore setting could not be saved: {error}"
        ))
    })?;
    write_global_bool_setting("gui.autosizefilelists", options.autosize_file_lists).map_err(
        |error| {
            io::Error::other(format!(
                "Other global options were saved, but gui.autosizefilelists could not be saved: {error}"
            ))
        },
    )?;
    write_global_bool_setting("gui.displayuntracked", options.show_untracked).map_err(|error| {
        io::Error::other(format!(
            "Recent repository limit and tab-restore setting were saved, but untracked-file setting could not be saved: {error}"
        ))
    })?;
    let stage_untracked = match options.stage_untracked {
        StageUntrackedPolicy::Yes => "yes",
        StageUntrackedPolicy::No => "no",
        StageUntrackedPolicy::Ask => "ask",
    };
    let output = git_config_output(
        None,
        &[
            "--global",
            "--replace-all",
            "gui.stageuntracked",
            stage_untracked,
        ],
    )?;
    if !output.status.success() {
        return Err(io::Error::other(format!(
            "Recent repository, tab-restore, and untracked-display settings were saved, but gui.stageuntracked could not be saved: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    let output = git_config_output(
        None,
        &[
            "--global",
            "--replace-all",
            "gui.diffcontext",
            &options.diff_context_lines.to_string(),
        ],
    )?;
    if !output.status.success() {
        return Err(io::Error::other(format!(
            "Other global options were saved, but gui.diffcontext could not be saved: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    write_global_bool_setting("gui.diffwholefile", options.diff_whole_file).map_err(|error| {
        io::Error::other(format!(
            "Other global options were saved, but gui.diffwholefile could not be saved: {error}"
        ))
    })?;
    write_global_bool_setting("gui.textconv", options.textconv_enabled).map_err(|error| {
        io::Error::other(format!(
            "Other global options were saved, but gui.textconv could not be saved: {error}"
        ))
    })?;
    write_global_bool_setting("gui.warndetachedcommit", options.warn_detached_commit).map_err(
        |error| {
            io::Error::other(format!(
                "Other global options were saved, but gui.warndetachedcommit could not be saved: {error}"
            ))
        },
    )?;
    write_global_bool_setting("gui.pruneduringfetch", options.prune_during_fetch).map_err(
        |error| {
            io::Error::other(format!(
                "Other global options were saved, but gui.pruneduringfetch could not be saved: {error}"
            ))
        },
    )?;
    write_global_bool_setting(
        "gui.matchtrackingbranch",
        options.match_tracking_branch,
    )
    .map_err(|error| {
        io::Error::other(format!(
            "Other global options were saved, but gui.matchtrackingbranch could not be saved: {error}"
        ))
    })?;
    write_global_bool_setting("gui.trustmtime", options.trust_modification_time).map_err(
        |error| {
            io::Error::other(format!(
                "Other global options were saved, but gui.trustmtime could not be saved: {error}"
            ))
        },
    )?;
    write_global_bool_setting("gui.fastcopyblame", options.fast_copy_blame).map_err(|error| {
        io::Error::other(format!(
            "Other global options were saved, but gui.fastcopyblame could not be saved: {error}"
        ))
    })?;
    let history_context_output = git_config_output(
        None,
        &[
            "--global",
            "--replace-all",
            "gui.blamehistoryctx",
            &options.blame_history_context.to_string(),
        ],
    )?;
    if !history_context_output.status.success() {
        return Err(io::Error::other(format!(
            "Other global options were saved, but gui.blamehistoryctx could not be saved: {}",
            String::from_utf8_lossy(&history_context_output.stderr).trim()
        )));
    }
    let threshold_output = git_config_output(
        None,
        &[
            "--global",
            "--replace-all",
            "gui.copyblamethreshold",
            &options.copy_blame_threshold.to_string(),
        ],
    )?;
    if !threshold_output.status.success() {
        return Err(io::Error::other(format!(
            "Other global options were saved, but gui.copyblamethreshold could not be saved: {}",
            String::from_utf8_lossy(&threshold_output.stderr).trim()
        )));
    }
    let tab_size_output = git_config_output(
        None,
        &[
            "--global",
            "--replace-all",
            "gui.tabsize",
            &options.tab_size.to_string(),
        ],
    )?;
    if !tab_size_output.status.success() {
        return Err(io::Error::other(format!(
            "Other global options were saved, but gui.tabsize could not be saved: {}",
            String::from_utf8_lossy(&tab_size_output.stderr).trim()
        )));
    }
    write_global_bool_setting("merge.summary", options.merge_summary).map_err(|error| {
        io::Error::other(format!(
            "Other global options were saved, but merge.summary could not be saved: {error}"
        ))
    })?;
    let verbosity_output = git_config_output(
        None,
        &[
            "--global",
            "--replace-all",
            "merge.verbosity",
            &options.merge_verbosity.to_string(),
        ],
    )?;
    if !verbosity_output.status.success() {
        return Err(io::Error::other(format!(
            "Other global options were saved, but merge.verbosity could not be saved: {}",
            String::from_utf8_lossy(&verbosity_output.stderr).trim()
        )));
    }
    write_global_bool_setting("merge.diffstat", options.merge_diffstat).map_err(|error| {
        io::Error::other(format!(
            "Other global options were saved, but merge.diffstat could not be saved: {error}"
        ))
    })?;
    write_merge_tool(None, &options.merge_tool).map_err(|error| {
        io::Error::other(format!(
            "Other global options were saved, but merge.tool could not be saved: {error}"
        ))
    })?;
    write_scoped_string_setting(None, "gui.diffopts", &options.diff_options)?;
    let width_output = git_config_output(
        None,
        &[
            "--global",
            "--replace-all",
            "gui.commitmsgwidth",
            &options.commit_message_width.to_string(),
        ],
    )?;
    if !width_output.status.success() {
        return Err(io::Error::other(format!(
            "Other global options were saved, but gui.commitmsgwidth could not be saved: {}",
            String::from_utf8_lossy(&width_output.stderr).trim()
        )));
    }
    write_scoped_string_setting(None, "gui.newbranchtemplate", &options.new_branch_template)?;
    write_scoped_string_setting(None, "gui.browser", &options.browser_command)?;
    write_scoped_string_setting(None, "user.name", &options.user_name)?;
    write_scoped_string_setting(None, "user.email", &options.user_email)?;
    write_global_spelling_dictionary(&options.spelling_dictionary).map_err(|error| {
        io::Error::other(format!(
            "Other global options were saved, but gui.spellingdictionary could not be saved: {error}"
        ))
    })?;
    write_scoped_string_setting(None, "gui.fontui", &options.ui_font.git_config_value())?;
    write_scoped_string_setting(None, "gui.fontdiff", &options.diff_font.git_config_value())?;
    Ok(())
}

fn merge_recent_repositories(first: &[String], second: &[String]) -> Vec<String> {
    let mut recent: Vec<String> = Vec::new();
    for path in first.iter().chain(second.iter()) {
        if !path.is_empty()
            && !recent
                .iter()
                .any(|existing| same_recent_path(existing, path))
        {
            recent.push(path.clone());
        }
    }
    recent
}

fn limit_recent_repositories(recent: Vec<String>, limit: usize) -> Vec<String> {
    let skip = recent.len().saturating_sub(limit);
    recent.into_iter().skip(skip).collect()
}

fn remember_recent_repository(recent: &mut Vec<String>, path: String, limit: usize) {
    recent.retain(|existing| !same_recent_path(existing, &path));
    recent.push(path);
    *recent = limit_recent_repositories(std::mem::take(recent), limit);
}

fn is_status_visible(status: &FileStatus, show_untracked: bool) -> bool {
    show_untracked || status.index_status != '?'
}

fn repository_window_title(root: Option<&Path>) -> String {
    let Some(root) = root else {
        return "Git GUI Rust - egui".to_owned();
    };
    let name = root
        .file_name()
        .unwrap_or_else(|| root.as_os_str())
        .to_string_lossy();
    format!("{name} - Git GUI Rust")
}

fn same_recent_path(first: &str, second: &str) -> bool {
    if cfg!(windows) {
        first
            .replace('\\', "/")
            .eq_ignore_ascii_case(&second.replace('\\', "/"))
    } else {
        first == second
    }
}

fn repository_tab_label(root: &Path, branch: &str) -> String {
    let name = root
        .file_name()
        .unwrap_or_else(|| root.as_os_str())
        .to_string_lossy();
    format!("{name}  [{branch}]")
}

fn repository_tab_hover_text(tab: &RepoTab) -> String {
    let mut text = if tab.head.is_empty() {
        tab.repository.root().display().to_string()
    } else {
        format!("{}\n{}", tab.repository.root().display(), tab.head)
    };
    if let Some(story_id) = &tab.story_id {
        text.push_str("\n\nStory: ");
        text.push_str(story_id);
        match &tab.story_details {
            StoryDetailsState::Ready(details) => {
                text.push_str(" - ");
                text.push_str(&details.title);
                if !details.description.trim().is_empty() {
                    let preview: String = details.description.chars().take(600).collect();
                    text.push_str("\n\n");
                    text.push_str(&preview);
                    if details.description.chars().count() > 600 {
                        text.push_str("...");
                    }
                }
            }
            StoryDetailsState::Loading => {
                text.push_str(" - Loading...");
            }
            StoryDetailsState::Error(error) => {
                text.push_str(" - Unavailable (Details / Refresh)\n");
                text.push_str(error);
            }
            StoryDetailsState::Idle => {}
        }
    }
    text
}

fn repository_tab_button(ui: &mut egui::Ui, tab: &RepoTab, selected: bool) -> egui::Response {
    repository_tab_button_with_label(
        ui,
        repository_tab_label(tab.repository.root(), &tab.head),
        selected,
        repository_tab_hover_text(tab),
    )
}

fn repository_tab_button_with_label(
    ui: &mut egui::Ui,
    label: String,
    selected: bool,
    hover_text: String,
) -> egui::Response {
    ui.scope(|ui| {
        ui.spacing_mut().button_padding = egui::vec2(14.0, 5.0);
        ui.add(
            egui::Button::new(label)
                .selected(selected)
                .sense(egui::Sense::click_and_drag())
                .fill(if selected {
                    egui::Color32::WHITE
                } else {
                    egui::Color32::from_rgb(217, 217, 217)
                })
                .stroke(egui::Stroke::new(
                    2.0,
                    if selected {
                        egui::Color32::from_rgb(26, 26, 26)
                    } else {
                        egui::Color32::from_rgb(77, 77, 77)
                    },
                ))
                .corner_radius(0.0),
        )
        .on_hover_text(hover_text)
    })
    .inner
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
enum TabGroupKey {
    Repository(PathBuf),
    Story(String),
}

impl TabGroupKey {
    fn label(&self) -> String {
        match self {
            Self::Story(story_id) => story_id.clone(),
            Self::Repository(common_dir) => {
                let path = if common_dir.file_name() == Some(OsStr::new(".git")) {
                    common_dir.parent().unwrap_or(common_dir)
                } else {
                    common_dir
                };
                path.file_name()
                    .unwrap_or(path.as_os_str())
                    .to_string_lossy()
                    .into_owned()
            }
        }
    }
}

struct TabGroup {
    key: Option<TabGroupKey>,
    indices: Vec<usize>,
}

fn group_tabs(tabs: &[RepoTab], grouping: TabGrouping) -> Vec<TabGroup> {
    if grouping == TabGrouping::Story {
        let stories: Vec<_> = tabs.iter().map(|tab| tab.story_id.clone()).collect();
        return group_story_tabs(&stories)
            .into_iter()
            .map(|(story, indices)| TabGroup {
                key: story.map(TabGroupKey::Story),
                indices,
            })
            .collect();
    }
    let mut groups: Vec<TabGroup> = Vec::new();
    for (index, tab) in tabs.iter().enumerate() {
        let key = (grouping == TabGrouping::Repository)
            .then(|| TabGroupKey::Repository(tab.repository.common_dir().to_path_buf()));
        if let Some(group) = groups
            .iter_mut()
            .find(|group| key.is_some() && group.key == key)
        {
            group.indices.push(index);
        } else {
            groups.push(TabGroup {
                key,
                indices: vec![index],
            });
        }
    }
    groups
}

fn tab_group_state(
    context: &egui::Context,
    key: &TabGroupKey,
) -> egui::collapsing_header::CollapsingState {
    egui::collapsing_header::CollapsingState::load_with_default_open(
        context,
        egui::Id::unique(("repository-tab-group", key)),
        true,
    )
}

#[derive(Default)]
struct TabStripAction {
    selected_tab: Option<usize>,
    close_tab: Option<usize>,
    reorder_tab: Option<(usize, usize)>,
    open_worktrees_for_tab: Option<usize>,
    story_override_for_tab: Option<(usize, Option<String>)>,
    story_error: Option<String>,
}

fn attach_tab_interactions(
    response: &egui::Response,
    index: usize,
    tab: &RepoTab,
    can_close: bool,
    can_reorder: bool,
    action: &mut TabStripAction,
) {
    let drag_source_id = egui::Id::unique("repository-tab-drag-source");
    let drag_target_id = egui::Id::unique("repository-tab-drag-target");
    if can_reorder {
        if response.drag_started() {
            response.ctx.data_mut(|data| {
                data.insert_temp(drag_source_id, index);
                data.remove::<usize>(drag_target_id);
            });
        }
        if response.hovered()
            && response
                .ctx
                .data(|data| data.get_temp::<usize>(drag_source_id))
                .is_some()
        {
            response
                .ctx
                .data_mut(|data| data.insert_temp(drag_target_id, index));
        }
        if response.drag_stopped()
            && let Some(source) = response
                .ctx
                .data(|data| data.get_temp::<usize>(drag_source_id))
        {
            let target = response
                .ctx
                .data(|data| data.get_temp::<usize>(drag_target_id))
                .unwrap_or(index);
            if source != target {
                action.reorder_tab = Some((source, target));
            }
            response.ctx.data_mut(|data| {
                data.remove::<usize>(drag_source_id);
                data.remove::<usize>(drag_target_id);
            });
        }
    }
    if response.clicked() {
        action.selected_tab = Some(index);
    }
    if can_close && response.clicked_by(egui::PointerButton::Middle) {
        action.close_tab = Some(index);
    }
    let input_id = egui::Id::unique(("tab-story-context-input", tab.repository.root()));
    response.context_menu(|ui| {
        if ui.button("Worktrees...").clicked() {
            action.open_worktrees_for_tab = Some(index);
            ui.close();
        }
        ui.menu_button("Story assignment...", |ui| {
            let mut story_input = ui
                .ctx()
                .data_mut(|data| data.get_temp::<String>(input_id))
                .unwrap_or_else(|| tab.story_override.clone().unwrap_or_default());
            ui.label(tab.repository.root().display().to_string());
            ui.label("Story number (blank = detect from branch):");
            let text_response = ui.add_sized(
                [140.0, 24.0],
                egui::TextEdit::singleline(&mut story_input).hint_text("Story ID"),
            );
            ui.ctx()
                .data_mut(|data| data.insert_temp(input_id, story_input.clone()));
            let save_pressed = ui.button("Save").clicked()
                || (text_response.lost_focus()
                    && ui.input(|input| input.key_pressed(egui::Key::Enter)));
            if save_pressed {
                let trimmed = story_input.trim().to_owned();
                if trimmed.is_empty() {
                    action.story_override_for_tab = Some((index, None));
                    ui.ctx().data_mut(|data| data.remove::<String>(input_id));
                    ui.close();
                } else if is_valid_story_id(&trimmed) {
                    action.story_override_for_tab = Some((index, Some(trimmed)));
                    ui.ctx().data_mut(|data| data.remove::<String>(input_id));
                    ui.close();
                } else {
                    action.story_error =
                        Some("Enter a positive story ID without leading zeroes.".to_owned());
                }
            }
            if tab.story_override.is_some() && ui.button("Auto (from branch)").clicked() {
                action.story_override_for_tab = Some((index, None));
                ui.ctx().data_mut(|data| data.remove::<String>(input_id));
                ui.close();
            }
        });
        if can_close {
            ui.separator();
            if ui.button("Close Tab").clicked() {
                action.close_tab = Some(index);
                ui.close();
            }
        }
    });
}

fn show_tab_group(
    ui: &mut egui::Ui,
    key: &TabGroupKey,
    indices: &[usize],
    tabs: &[RepoTab],
    active_tab: usize,
    open_all: Option<bool>,
    action: &mut TabStripAction,
) {
    let colors = [
        (78, 121, 167),
        (89, 161, 79),
        (225, 87, 89),
        (176, 122, 161),
        (242, 142, 43),
        (118, 183, 178),
        (237, 201, 72),
        (255, 157, 167),
        (156, 117, 95),
        (186, 176, 172),
    ];
    let grouping = match key {
        TabGroupKey::Story(_) => TabGrouping::Story,
        TabGroupKey::Repository(_) => TabGrouping::Repository,
    };
    let label = key.label();
    let description = match key {
        TabGroupKey::Story(_) => format!("story {label}"),
        TabGroupKey::Repository(path) => format!("repository {}", path.display()),
    };
    let color_index = ui.ctx().data_mut(|data| {
        let groups = data.get_temp_mut_or_default::<Vec<TabGroupKey>>(egui::Id::unique((
            "tab-group-colors",
            grouping,
        )));
        if let Some(index) = groups.iter().position(|group| group == key) {
            index
        } else {
            groups.push(key.clone());
            groups.len() - 1
        }
    });
    let (r, g, b) = colors[color_index % colors.len()];
    let color = egui::Color32::from_rgb(r, g, b);
    let mut state = tab_group_state(ui.ctx(), key);
    if let Some(open) = open_all {
        state.set_open(open);
    }
    let mut toggled = false;
    if indices.len() > 1 {
        if ui
            .add(
                egui::Button::new(
                    egui::RichText::new(if state.is_open() { "-" } else { "+" })
                        .monospace()
                        .size(18.0)
                        .color(egui::Color32::WHITE),
                )
                .min_size(egui::vec2(22.0, 18.0))
                .fill(color)
                .corner_radius(0.0),
            )
            .on_hover_text(format!(
                "{} {description}",
                if state.is_open() {
                    "Collapse"
                } else {
                    "Expand"
                }
            ))
            .clicked()
        {
            state.toggle(ui);
            toggled = true;
        }
    } else {
        let (rect, response) = ui.allocate_exact_size(egui::vec2(22.0, 18.0), egui::Sense::hover());
        ui.painter().rect_filled(rect, 0.0, color);
        response.on_hover_text(&description);
    }
    state.store(ui.ctx());
    let representative_id = egui::Id::unique(("tab-group-representative", key));
    let representative = ui.ctx().data_mut(|data| {
        let previous = data.get_temp::<PathBuf>(representative_id);
        let index = indices
            .iter()
            .copied()
            .find(|index| *index == active_tab)
            .or_else(|| {
                indices
                    .iter()
                    .copied()
                    .find(|index| previous.as_deref() == Some(tabs[*index].repository.root()))
            })
            .or_else(|| indices.first().copied());
        if let Some(index) = index {
            data.insert_temp(
                representative_id,
                tabs[index].repository.root().to_path_buf(),
            );
        }
        index
    });
    let expanded = state.is_open() || indices.len() == 1;
    let can_close = tabs.len() > 1;
    for &index in indices {
        if !expanded && Some(index) != representative {
            continue;
        }
        let tab = &tabs[index];
        let label = if expanded {
            let tab_label = repository_tab_label(tab.repository.root(), &tab.head);
            match key {
                TabGroupKey::Story(_) => format!("{label} | {tab_label}"),
                TabGroupKey::Repository(_) => tab_label,
            }
        } else {
            format!("{label} (+{})", indices.len() - 1)
        };
        let response = repository_tab_button_with_label(
            ui,
            label,
            index == active_tab,
            repository_tab_hover_text(tab),
        );
        if index == active_tab && (toggled || open_all.is_some()) {
            response.scroll_to_me(None);
        }
        attach_tab_interactions(&response, index, tab, can_close, false, action);
    }
}

#[derive(Default)]
struct RepoTabUiResult {
    open_worktree: Option<PathBuf>,
    open_submodule: Option<PathBuf>,
    story_override_changed: bool,
    worktrees_expanded_changed: bool,
}

fn file_list_content_width<'a>(
    ui: &egui::Ui,
    statuses: impl Iterator<Item = &'a FileStatus>,
) -> f32 {
    let font = egui::TextStyle::Button.resolve(ui.style());
    let color = ui.visuals().text_color();
    statuses
        .map(|status| {
            24.0 + ui
                .painter()
                .layout_no_wrap(status.path.display().to_string(), font.clone(), color)
                .size()
                .x
        })
        .fold(0.0, f32::max)
}

impl RepoTab {
    fn show_file_list(
        &mut self,
        ui: &mut egui::Ui,
        staged: bool,
        actions: &mut Vec<Action>,
    ) -> bool {
        let busy = self.operation_running();
        let statuses: Vec<_> = self
            .file_list(staged)
            .filter(|status| staged || is_status_visible(status, self.show_untracked))
            .collect();
        let window_focused = ui.input(|input| input.focused);
        let selection_color = if window_focused && self.file_list_focus == Some(staged) {
            ui.visuals().selection.bg_fill
        } else {
            inactive_selection_color(ui.visuals().selection.bg_fill)
        };
        let (title, color) = if staged {
            (
                "Staged Changes (Will Commit)",
                egui::Color32::from_rgb(144, 238, 144),
            )
        } else {
            ("Unstaged Changes", egui::Color32::from_rgb(255, 160, 122))
        };
        egui::Frame::new()
            .fill(color)
            .inner_margin(egui::Margin::symmetric(5, 3))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.label(egui::RichText::new(title).color(egui::Color32::BLACK));
            });
        egui::Frame::new()
            .fill(egui::Color32::WHITE)
            .show(ui, |ui| {
                ui.set_min_size(ui.available_size());
                let content_style = ui.style().clone();
                configure_scrollbar_style(ui);
                egui::ScrollArea::both()
                    .id_salt(if staged {
                        "staged-files"
                    } else {
                        "unstaged-files"
                    })
                    .scroll_bar_visibility(
                        egui::containers::scroll_area::ScrollBarVisibility::AlwaysVisible,
                    )
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.set_style(content_style);
                        let row_height = ui.text_style_height(&egui::TextStyle::Button) + 2.0;
                        ui.spacing_mut().interact_size.y = row_height;
                        ui.spacing_mut().button_padding.y = 0.0;
                        ui.spacing_mut().button_padding.x = 0.0;
                        ui.spacing_mut().item_spacing.y = 0.0;
                        ui.spacing_mut().item_spacing.x = 0.0;
                        let row_width = ui
                            .available_width()
                            .max(file_list_content_width(ui, statuses.iter().copied()));
                        let mut focused = false;
                        for status in statuses {
                            let selected = self
                                .selected_files
                                .contains(&(status.path.clone(), staged))
                                || (self.selected_files.is_empty()
                                    && matches!(
                                        &self.selection,
                                        Some(Selection::File {
                                            path,
                                            staged: selection_staged,
                                            ..
                                        }) if path == &status.path && *selection_staged == staged
                                    ));
                            let (icon_clicked, clicked, row_focused) = ui
                                .allocate_ui_with_layout(
                                    egui::vec2(row_width, row_height),
                                    egui::Layout::left_to_right(egui::Align::Center),
                                    |ui| {
                                        ui.set_min_size(egui::vec2(row_width, row_height));
                                        let row_rect = ui.max_rect();
                                        let row_response = ui.interact(
                                            row_rect,
                                            ui.scope_id().with((
                                                "file-row",
                                                self.repository.root(),
                                                &status.path,
                                                staged,
                                            )),
                                            egui::Sense::click(),
                                        );
                                        let hovered = ui.rect_contains_pointer(row_rect);
                                        let row_fill = if selected {
                                            Some(selection_color)
                                        } else if hovered {
                                            Some(ui.visuals().widgets.hovered.bg_fill)
                                        } else {
                                            None
                                        };
                                        if let Some(fill) = row_fill {
                                            ui.painter().rect_filled(row_rect, 0.0, fill);
                                        }
                                        let icon_response = ui
                                            .allocate_response(
                                                egui::vec2(24.0, row_height),
                                                egui::Sense::click(),
                                            )
                                            .on_hover_text(if staged {
                                                "Click icon to unstage file"
                                            } else {
                                                "Click icon to stage file"
                                            });
                                        draw_file_list_icon(
                                            ui.ctx(),
                                            ui.painter(),
                                            icon_response.rect,
                                            file_list_icon(status, staged),
                                        );
                                        let mut toggled_submodule = false;
                                        if status.is_submodule {
                                            let expanded =
                                                self.expanded_submodules.contains_key(&status.path);
                                            let toggle =
                                                ui.small_button(if expanded { "−" } else { "+" });
                                            if toggle.clicked() {
                                                toggled_submodule = true;
                                                actions.push(Action::ToggleSubmodule(
                                                    status.path.clone(),
                                                ));
                                            }
                                        }
                                        let label_response = ui
                                            .scope(|ui| {
                                                ui.visuals_mut().selection.bg_fill =
                                                    selection_color;
                                                ui.add(
                                                    egui::Button::selectable(
                                                        selected,
                                                        status.path.display().to_string(),
                                                    )
                                                    .wrap_mode(egui::TextWrapMode::Extend)
                                                    .stroke(egui::Stroke::NONE)
                                                    .corner_radius(0.0),
                                                )
                                            })
                                            .inner;
                                        if icon_response.clicked() || row_response.clicked() {
                                            ui.memory_mut(|memory| {
                                                memory.request_focus(label_response.id);
                                            });
                                        }
                                        (
                                            !toggled_submodule && icon_response.clicked(),
                                            !toggled_submodule
                                                && (row_response.clicked()
                                                    || label_response.clicked()),
                                            label_response.has_focus(),
                                        )
                                    },
                                )
                                .inner;
                            focused |= row_focused;
                            if icon_clicked {
                                actions.push(Action::SelectFile {
                                    path: status.path.clone(),
                                    index_status: status.index_status,
                                    staged,
                                });
                                if !busy {
                                    actions.push(if staged {
                                        Action::Unstage(status.path.clone())
                                    } else {
                                        Action::Stage(status.path.clone())
                                    });
                                }
                            } else if clicked {
                                let modifiers = ui.input(|input| input.modifiers);
                                if modifiers.ctrl || modifiers.shift {
                                    actions.push(Action::ExtendFileSelection {
                                        path: status.path.clone(),
                                        index_status: status.index_status,
                                        staged,
                                        toggle: modifiers.ctrl && !modifiers.shift,
                                    });
                                } else {
                                    actions.push(Action::SelectFile {
                                        path: status.path.clone(),
                                        index_status: status.index_status,
                                        staged,
                                    });
                                }
                            }
                            if let Some(children) = self.expanded_submodules.get(&status.path) {
                                for child in children {
                                    ui.horizontal(|ui| {
                                        ui.add_space(40.0);
                                        ui.colored_label(
                                            egui::Color32::from_gray(110),
                                            format!(
                                                "{}{}",
                                                match (child.index_status, child.worktree_status) {
                                                    ('?', '?') => "? ",
                                                    (_, 'D') => "D ",
                                                    (_, 'M') => "M ",
                                                    ('M', _) => "S ",
                                                    _ => "  ",
                                                },
                                                child.path.display()
                                            ),
                                        );
                                    });
                                }
                            } else if self.loading_submodules.contains(&status.path) {
                                ui.horizontal(|ui| {
                                    ui.add_space(40.0);
                                    ui.spinner();
                                    ui.label("Loading nested changes...");
                                });
                            }
                        }
                        focused
                    })
                    .inner
            })
            .inner
    }

    fn measure_file_column_content_width(&mut self, ui: &egui::Ui) -> f32 {
        if let Some(width) = self.file_column_content_width {
            return width;
        }
        let mut width: f32 = 0.0;
        for staged in [false, true] {
            width = width.max(file_list_content_width(
                ui,
                self.file_list(staged)
                    .filter(|status| staged || is_status_visible(status, self.show_untracked)),
            ));
        }
        self.file_column_content_width = Some(width);
        width
    }

    fn new(repository: Repository) -> Self {
        let mut tab = Self {
            repository,
            head: String::new(),
            branches: Vec::new(),
            remote_branches: Vec::new(),
            tags: Vec::new(),
            tag_draft: None,
            file_browser: None,
            conflict_base_preview: None,
            blame_commit_preview: None,
            blame_history_preview: None,
            branches_receiver: None,
            gui_tools: Vec::new(),
            unmerged_revisions: Vec::new(),
            base_branch: None,
            selected_branch: String::new(),
            commits: Vec::new(),
            commits_receiver: None,
            worktrees: Vec::new(),
            worktrees_state: WorktreesState::Idle,
            worktrees_receiver: None,
            worktrees_expanded: false,
            show_history: false,
            story_override: None,
            story_id_input: String::new(),
            story_id: None,
            ado_organization: None,
            ado_repository_web_url: None,
            head_commit_id: None,
            amend_author: None,
            story_details: StoryDetailsState::Idle,
            story_details_receiver: None,
            show_story_details: false,
            statuses: Vec::new(),
            expanded_submodules: HashMap::new(),
            loading_submodules: Vec::new(),
            show_untracked: true,
            autosize_file_lists: true,
            file_column_content_width: None,
            file_column_pinned: false,
            file_list_split_counts: None,
            file_list_split_pinned: false,
            file_list_focus: None,
            stage_untracked: StageUntrackedPolicy::Ask,
            merge_in_progress: false,
            selection: None,
            selected_files: HashSet::new(),
            selection_anchor: None,
            selected_hunk: 0,
            selected_change: 0,
            selected_change_range: None,
            selected_change_anchor: None,
            scroll_to_selected_change: false,
            diff: String::new(),
            diff_uses_textconv: false,
            diff_legacy_encoding: None,
            file_encoding_overrides: HashMap::new(),
            spelling_result: None,
            diff_revision: 0,
            diff_receiver: None,
            search: DiffSearch::default(),
            search_open: false,
            diff_context_lines: 3,
            diff_whole_file: false,
            ignore_whitespace: false,
            tab_size: 8,
            commit_message_width: 75,
            commit_comment_prefix: "#".to_owned(),
            commit_message: String::new(),
            last_revert: None,
            amend: false,
            new_commit_draft: None,
            branch_name: String::new(),
            rename_branch_name: String::new(),
            selected_remote_branches: HashSet::new(),
            delete_remote_merge_check: true,
            delete_remote_merged_into: None,
            match_tracking_branch: false,
            status_message: String::new(),
            confirmation: None,
            operation_receiver: None,
            operation_cancellation: None,
            refresh_pending: false,
            refreshes_started: 0,
            tool_output: None,
            tool_dialog: None,
            remotes: Vec::new(),
            selected_remote: String::new(),
            remote_draft: None,
            prune_on_fetch: false,
            upstream: None,
            prefilled_commit_message: None,
        };
        tab.refresh_match_tracking_branch();
        match tab.repository.autosize_file_lists() {
            Ok(enabled) => tab.autosize_file_lists = enabled,
            Err(error) => tab.status_message = error.to_string(),
        }
        match tab.repository.tab_size() {
            Ok(tab_size) => tab.tab_size = tab_size,
            Err(error) => tab.status_message = error.to_string(),
        }
        match tab.repository.commit_message_width() {
            Ok(width) => tab.commit_message_width = width,
            Err(error) => tab.status_message = error.to_string(),
        }
        match tab.repository.commit_comment_prefix() {
            Ok(prefix) => tab.commit_comment_prefix = prefix,
            Err(error) => tab.status_message = error.to_string(),
        }
        if tab.branch_name.is_empty() {
            match tab.repository.new_branch_template() {
                Ok(template) => tab.branch_name = template,
                Err(error) => tab.status_message = error.to_string(),
            }
        }
        tab.start_operation(GitOperation::Refresh);
        tab
    }

    fn operation_running(&self) -> bool {
        self.operation_receiver.is_some()
    }

    fn set_show_untracked(&mut self, show_untracked: bool) {
        self.show_untracked = show_untracked;
        self.file_column_content_width = None;
        if !show_untracked
            && matches!(
                &self.selection,
                Some(Selection::File {
                    index_status: '?',
                    staged: false,
                    ..
                })
            )
        {
            self.selection = None;
            self.diff.clear();
            self.diff_receiver = None;
            self.diff_revision = self.diff_revision.wrapping_add(1);
            self.search = DiffSearch::default();
        }
    }

    fn start_operation(&mut self, operation: GitOperation) {
        if self.operation_running() {
            self.status_message = "Another Git operation is still running.".to_owned();
            return;
        }
        if let GitOperation::PushTag { remote, .. } | GitOperation::DeleteRemoteTag { remote, .. } =
            &operation
        {
            if let Some(draft) = &mut self.tag_draft {
                if draft.remote == *remote {
                    draft.remote_tags = None;
                    draft.selected_remote_tag.clear();
                }
            }
        }
        if matches!(operation, GitOperation::Refresh) {
            self.refreshes_started += 1;
        }
        let repository = self.repository.clone();
        let (sender, receiver) = mpsc::channel();
        let cancellation = CancellationToken::default();
        self.operation_cancellation = operation.is_network().then(|| cancellation.clone());
        self.operation_receiver = Some(receiver);
        thread::spawn(move || {
            let _ = sender.send(run_git_operation(repository, operation, cancellation));
        });
    }

    fn poll_operation(&mut self, context: &egui::Context) -> bool {
        let mut commit_succeeded = false;
        match self.operation_receiver.as_ref().map(Receiver::try_recv) {
            Some(Ok(outcome)) => {
                self.operation_receiver = None;
                commit_succeeded = self.apply_operation_outcome(outcome);
                context.request_repaint();
            }
            Some(Err(TryRecvError::Disconnected)) => {
                self.operation_receiver = None;
                self.operation_cancellation = None;
                self.status_message = "Git worker stopped before returning a result.".to_owned();
                context.request_repaint();
            }
            Some(Err(TryRecvError::Empty)) => {
                context.request_repaint_after(Duration::from_millis(100));
            }
            None => {}
        }
        if self.refresh_pending && !self.operation_running() {
            self.refresh_pending = false;
            self.start_operation(GitOperation::Refresh);
            context.request_repaint();
        }
        commit_succeeded
    }

    fn request_rescan(&mut self) {
        if self.operation_running() {
            self.refresh_pending = true;
        } else {
            self.start_operation(GitOperation::Refresh);
        }
    }

    fn apply_operation_outcome(&mut self, outcome: OperationOutcome) -> bool {
        self.operation_cancellation = None;
        let commit_succeeded = matches!(
            &outcome,
            OperationOutcome::Completed { effects, .. } if effects.clear_commit_message
        );
        let (mut effects, refresh) = match outcome {
            OperationOutcome::Failed(error) => {
                self.loading_submodules.clear();
                self.status_message = error;
                return false;
            }
            OperationOutcome::Cancelled { refresh } => (
                OperationEffects {
                    invalidate_remote_tags: self
                        .tag_draft
                        .as_ref()
                        .map(|draft| draft.remote.clone()),
                    message: Some(
                        "Git operation cancelled. Changes already applied were not rolled back; \
                         verify repository and remote state."
                            .to_owned(),
                    ),
                    ..OperationEffects::default()
                },
                Some(refresh),
            ),
            OperationOutcome::Completed { effects, refresh } => (effects, refresh),
        };
        if effects.clear_branch_name {
            match self.repository.new_branch_template() {
                Ok(template) => self.branch_name = template,
                Err(error) => {
                    self.branch_name.clear();
                    self.status_message = error.to_string();
                }
            }
        }
        if effects.clear_revert_undo {
            self.last_revert = None;
        }
        if let Some(undo) = effects.revert_undo.take() {
            self.last_revert = Some(undo);
        }
        if effects.clear_commit_message {
            self.commit_message.clear();
            self.amend = false;
            self.amend_author = None;
            self.new_commit_draft = None;
            self.prefilled_commit_message = None;
        }
        if let Some(message) = effects.amend_message.take() {
            self.new_commit_draft = Some(std::mem::replace(&mut self.commit_message, message));
            self.amend = true;
        }
        if let Some(author) = effects.amend_author.take() {
            self.amend_author = author;
        }
        if let Some(message) = effects.updated_commit_message.take() {
            self.commit_message = message;
        }
        if let Some(output) = effects.tool_output.take() {
            self.tool_output = Some(output);
        }
        if let Some(preview) = effects.conflict_base_preview.take() {
            self.conflict_base_preview = Some(preview);
        }
        if let Some(preview) = effects.blame_commit_preview.take() {
            self.blame_commit_preview = Some(preview);
        }
        if let Some(preview) = effects.blame_history_preview.take() {
            self.blame_history_preview = Some(preview);
        }
        if let Some(result) = effects.spelling_result.take() {
            self.spelling_result = Some(result);
        }
        if let Some((path, statuses)) = effects.submodule_status.take() {
            self.loading_submodules.retain(|loading| loading != &path);
            self.expanded_submodules.insert(path, statuses);
        }
        if let Some(browser) = &mut self.file_browser {
            if let Some(result) = effects.parent_blame.take()
                && browser.source == FileBrowserSource::Committed
                && browser.revision == result.revision
                && browser.preview.as_ref().is_some_and(|(path, preview)| {
                    path == &result.path && matches!(preview, FilePreview::Blame(_))
                })
            {
                browser.blame_history.push(BlameHistoryEntry {
                    revision: std::mem::replace(&mut browser.revision, result.parent.commit_id),
                    files: browser.files.replace(result.files),
                    preview: browser
                        .preview
                        .replace((result.parent.path, FilePreview::Blame(result.parent.lines))),
                    line_number: result.line_number,
                });
                browser.blame_scroll_to = Some(result.parent.line_number);
            }
            if let Some((revision, files)) = effects.tree_files.take() {
                if browser.source == FileBrowserSource::Committed && browser.revision == revision {
                    browser.files = Some(files);
                    browser.preview = None;
                }
            }
            if let Some((revision, path, text)) = effects.blob_preview.take() {
                if browser.source == FileBrowserSource::Committed && browser.revision == revision {
                    browser.preview = Some((path, text));
                }
            }
            if let Some(files) = effects.working_tree_files.take() {
                if browser.source == FileBrowserSource::WorkingTree {
                    browser.working_files = Some(files);
                    browser.preview = None;
                }
            }
            if let Some((path, preview)) = effects.working_tree_preview.take() {
                if browser.source == FileBrowserSource::WorkingTree {
                    browser.preview = Some((path, preview));
                }
            }
        }
        if let Some(refresh) = refresh {
            match refresh {
                Ok(data) => {
                    let preparation_error = self.apply_refresh(data, effects.select_file.is_none());
                    if let Some((path, prefer_staged)) = effects.select_file {
                        self.select_refreshed_file(path, prefer_staged);
                    }
                    match (effects.message, preparation_error) {
                        (Some(message), Some(error)) => {
                            self.status_message =
                                format!("{message} Commit message prefill failed: {error}")
                        }
                        (Some(message), None) => self.status_message = message,
                        (None, Some(error)) => {
                            self.status_message = format!("Commit message prefill failed: {error}")
                        }
                        (None, None) => {}
                    }
                }
                Err(error) => {
                    self.status_message = match effects.message {
                        Some(message) => format!("{message} Refresh failed: {error}"),
                        None => error,
                    };
                }
            }
        } else if let Some(message) = effects.message {
            self.status_message = message;
        }
        if effects.reload_branches {
            self.request_branches();
        }
        if effects.close_remote_dialog {
            self.remote_draft = None;
        }
        if effects.clear_tag_draft {
            if let Some(draft) = &mut self.tag_draft {
                draft.name.clear();
                draft.message.clear();
            }
        }
        if let Some(draft) = &mut self.tag_draft {
            if effects.invalidate_remote_tags.as_ref() == Some(&draft.remote) {
                draft.remote_tags = None;
                draft.selected_remote_tag.clear();
            }
            if let Some((remote, tags)) = effects.remote_tags {
                if remote == draft.remote {
                    draft.remote_tags = Some(tags);
                    draft.selected_remote_tag.clear();
                }
            }
        }
        commit_succeeded
    }

    fn apply_refresh(&mut self, data: RefreshData, keep_selection: bool) -> Option<String> {
        let full_refresh = data.full.is_some();
        let had_selection = self.selection.is_some();
        let previous_file = match self.selection.as_ref() {
            Some(Selection::File { path, staged, .. }) => self
                .file_list(*staged)
                .position(|status| status.path == *path)
                .map(|index| (path.clone(), *staged, index)),
            _ => None,
        };
        let previous_commit_kept =
            keep_selection && !full_refresh && matches!(self.selection, Some(Selection::Commit(_)));
        let snapshot = data.snapshot;
        if snapshot.merge_in_progress && !self.merge_in_progress {
            self.leave_amend_mode();
            self.amend = false;
        }
        let mut preparation_error = None;
        if !self.amend {
            match data.prepared_commit_message {
                Ok(message) => {
                    if self.commit_message.trim().is_empty()
                        || self.prefilled_commit_message.as_ref() == Some(&self.commit_message)
                    {
                        self.commit_message = message.clone().unwrap_or_default();
                        self.prefilled_commit_message = message;
                    }
                }
                Err(error) => preparation_error = Some(error),
            }
        }
        self.head = snapshot.head;
        self.selected_branch = self.head.clone();
        self.statuses = snapshot.statuses;
        self.expanded_submodules.retain(|path, _| {
            self.statuses
                .iter()
                .any(|status| status.is_submodule && status.path == *path)
        });
        self.file_column_content_width = None;
        self.merge_in_progress = snapshot.merge_in_progress;
        self.upstream = snapshot.upstream;
        self.request_branches();
        let story_id = self
            .story_override
            .clone()
            .or_else(|| story_id_from_branch(&self.head));
        if story_id != self.story_id {
            self.reset_story_details();
        }
        self.story_id = story_id;
        let next_file = previous_file
            .filter(|_| keep_selection)
            .and_then(|(path, staged, index)| self.refreshed_file_selection(&path, staged, index));
        let initial_file = if keep_selection && !had_selection {
            first_diff_selection(&self.statuses)
        } else {
            None
        };
        if let Some(selection) = next_file.or(initial_file) {
            let Selection::File { path, staged, .. } = &selection else {
                unreachable!("refreshed file selection must be a file")
            };
            self.selected_files.clear();
            self.selected_files.insert((path.clone(), *staged));
            self.selection_anchor = Some((path.clone(), *staged));
            self.selection = Some(selection);
            self.reload_selected_diff();
        } else if !previous_commit_kept {
            self.selected_files.clear();
            self.selection_anchor = None;
            self.selection = None;
            self.selected_hunk = 0;
            self.selected_change = 0;
            self.selected_change_range = None;
            self.selected_change_anchor = None;
            self.set_diff(if self.statuses.is_empty() {
                "Working tree is clean.".to_owned()
            } else {
                "Select a staged or unstaged file, or choose a commit.".to_owned()
            });
        }
        if let Some(full) = data.full {
            self.worktrees_state = WorktreesState::Idle;
            self.worktrees_receiver = None;
            let ado_organization = if self.story_id.is_some() {
                match full.ado_organization {
                    Ok(organization) => organization,
                    Err(error) => {
                        self.status_message = error;
                        None
                    }
                }
            } else {
                None
            };
            if ado_organization != self.ado_organization {
                self.reset_story_details();
            }
            self.ado_organization = ado_organization;
            match full.ado_repository_web_url {
                Ok(web_url) => self.ado_repository_web_url = web_url,
                Err(error) => {
                    self.status_message = error;
                    self.ado_repository_web_url = None;
                }
            }
            match full.head_commit_id {
                Ok(head_commit_id) => self.head_commit_id = head_commit_id,
                Err(error) => {
                    self.status_message = error;
                    self.head_commit_id = None;
                }
            }
            match full.remotes {
                Ok(remotes) => {
                    if !remotes.contains(&self.selected_remote) {
                        self.selected_remote = default_remote(&remotes, self.upstream.as_ref());
                    }
                    self.remotes = remotes;
                }
                Err(error) => self.status_message = error,
            }
            self.request_commits();
        }
        preparation_error
    }

    fn request_branches(&mut self) {
        let repository = self.repository.clone();
        let (sender, receiver) = mpsc::channel();
        self.branches.clear();
        self.remote_branches.clear();
        self.tags.clear();
        self.gui_tools.clear();
        self.unmerged_revisions.clear();
        self.base_branch = None;
        self.branches_receiver = Some(receiver);
        thread::spawn(move || {
            let load = || -> io::Result<BranchData> {
                let branches = repository.branches()?;
                let remote_branches = repository.remote_tracking_branches()?;
                let unmerged_revisions = repository
                    .unmerged_revisions()
                    .map_err(|error| error.to_string());
                let tools = resolve_gui_tools(&repository, &branches)
                    .map_err(|error| io::Error::other(format!("load Git GUI tools: {error}")));
                Ok(BranchData {
                    local: branches,
                    remote: remote_branches,
                    tags: repository.tags()?,
                    unmerged_revisions,
                    tools: tools.map_err(|error| error.to_string()),
                })
            };
            let _ = sender.send(load().map_err(|error| error.to_string()));
        });
    }

    fn selected_branch_label(&self) -> String {
        self.selected_branch
            .strip_prefix("refs/remotes/")
            .map(|branch| format!("{branch} (remote)"))
            .unwrap_or_else(|| self.selected_branch.clone())
    }

    fn refresh_match_tracking_branch(&mut self) {
        match self.repository.match_tracking_branch() {
            Ok(enabled) => self.match_tracking_branch = enabled,
            Err(error) => self.status_message = error.to_string(),
        }
    }

    fn poll_branches(&mut self, context: &egui::Context) {
        match self.branches_receiver.as_ref().map(Receiver::try_recv) {
            Some(Ok(result)) => {
                self.branches_receiver = None;
                match result {
                    Ok(data) => {
                        self.branches = data.local;
                        self.remote_branches = data.remote;
                        self.tags = data.tags;
                        if self
                            .delete_remote_merged_into
                            .as_ref()
                            .is_some_and(|branch| !self.branches.contains(branch))
                        {
                            self.delete_remote_merged_into = None;
                        }
                        if self.delete_remote_merged_into.is_none()
                            && self.branches.contains(&self.head)
                        {
                            self.delete_remote_merged_into = Some(self.head.clone());
                        }
                        match data.unmerged_revisions {
                            Ok(revisions) => self.unmerged_revisions = revisions,
                            Err(error) => self.status_message = error,
                        }

                        match data.tools {
                            Ok((tools, base_branch)) => {
                                self.gui_tools = tools;
                                self.base_branch = base_branch;
                            }
                            Err(error) => self.status_message = error,
                        }
                    }
                    Err(error) => self.status_message = error,
                }
                context.request_repaint();
            }
            Some(Err(TryRecvError::Disconnected)) => {
                self.branches_receiver = None;
                self.status_message = "Branch worker stopped before returning a result.".to_owned();
                context.request_repaint();
            }
            Some(Err(TryRecvError::Empty)) => {
                context.request_repaint_after(Duration::from_millis(100));
            }
            None => {}
        }
    }

    fn request_commits(&mut self) {
        let repository = self.repository.clone();
        let (sender, receiver) = mpsc::channel();
        self.commits.clear();
        self.commits_receiver = Some(receiver);
        thread::spawn(move || {
            let result = repository
                .recent_commits(30)
                .map_err(|error| error.to_string());
            let _ = sender.send(result);
        });
    }

    fn poll_commits(&mut self, context: &egui::Context) {
        match self.commits_receiver.as_ref().map(Receiver::try_recv) {
            Some(Ok(result)) => {
                self.commits_receiver = None;
                match result {
                    Ok(commits) => self.commits = commits,
                    Err(error) => self.status_message = error,
                }
                context.request_repaint();
            }
            Some(Err(TryRecvError::Disconnected)) => {
                self.commits_receiver = None;
                self.status_message =
                    "History worker stopped before returning a result.".to_owned();
                context.request_repaint();
            }
            Some(Err(TryRecvError::Empty)) => {
                context.request_repaint_after(Duration::from_millis(100));
            }
            None => {}
        }
    }

    fn request_worktrees(&mut self, context: egui::Context) {
        if matches!(
            &self.worktrees_state,
            WorktreesState::Loading | WorktreesState::Loaded
        ) {
            return;
        }
        let repository = self.repository.clone();
        let (sender, receiver) = mpsc::channel();
        self.worktrees_receiver = Some(receiver);
        self.worktrees_state = WorktreesState::Loading;
        thread::spawn(move || {
            let result = repository.worktrees().map_err(|error| error.to_string());
            let _ = sender.send(result);
            context.request_repaint();
        });
    }

    fn apply_worktrees_result(&mut self, result: Result<Vec<WorktreeInfo>, String>) {
        self.worktrees_receiver = None;
        match result {
            Ok(worktrees) => {
                self.worktrees = worktrees;
                self.worktrees_state = WorktreesState::Loaded;
            }
            Err(error) => self.worktrees_state = WorktreesState::Error(error),
        }
    }

    fn poll_worktrees(&mut self, context: &egui::Context) {
        let result = self.worktrees_receiver.as_ref().map(Receiver::try_recv);
        match result {
            Some(Ok(result)) => self.apply_worktrees_result(result),
            Some(Err(TryRecvError::Disconnected)) => {
                self.apply_worktrees_result(Err(
                    "Worktree worker stopped before returning a result.".to_owned(),
                ));
            }
            Some(Err(TryRecvError::Empty)) => {
                context.request_repaint_after(Duration::from_millis(100));
            }
            None => {}
        }
    }

    fn request_stage_all(&mut self) {
        let conflicts = self
            .statuses
            .iter()
            .filter(|status| status.is_unmerged())
            .count();
        if conflicts > 0 {
            self.confirmation = Some(Confirmation::StageAllWithConflicts(conflicts));
        } else {
            self.request_stage_all_with_policy();
        }
    }

    fn request_stage_all_with_policy(&mut self) {
        let untracked_count = self
            .statuses
            .iter()
            .filter(|status| {
                status.index_status == '?' && is_status_visible(status, self.show_untracked)
            })
            .count();
        match self.stage_untracked {
            StageUntrackedPolicy::Yes if self.show_untracked => {
                self.start_operation(GitOperation::StageAll)
            }
            StageUntrackedPolicy::No | StageUntrackedPolicy::Yes => {
                self.start_operation(GitOperation::StageTracked)
            }
            StageUntrackedPolicy::Ask if untracked_count > 0 => {
                self.confirmation = Some(Confirmation::StageUntracked(untracked_count));
            }
            StageUntrackedPolicy::Ask => self.start_operation(GitOperation::StageTracked),
        }
    }

    fn resolve_stage_untracked(&mut self, include_untracked: bool) {
        self.start_operation(if include_untracked {
            GitOperation::StageAll
        } else {
            GitOperation::StageTracked
        });
    }

    fn leave_amend_mode(&mut self) {
        if self.amend {
            if let Some(draft) = self.new_commit_draft.take() {
                self.commit_message = draft;
            }
            self.amend = false;
            self.amend_author = None;
        }
    }

    fn execute(&mut self, action: Action) {
        match action {
            Action::SetAmend(enabled) => {
                if enabled && !self.amend {
                    self.start_operation(GitOperation::PrepareAmend);
                } else if !enabled && !self.operation_running() {
                    if self.amend {
                        let draft = self
                            .new_commit_draft
                            .take()
                            .unwrap_or_else(|| self.commit_message.clone());
                        self.amend = false;
                        self.amend_author = None;
                        self.start_operation(GitOperation::LeaveAmend(draft));
                    }
                }
            }
            Action::BlameParent {
                revision,
                path,
                line,
            } => {
                self.start_operation(GitOperation::BlameParent {
                    revision,
                    path,
                    line,
                });
            }
            Action::BlameBack => {
                if let Some(browser) = &mut self.file_browser
                    && let Some(previous) = browser.blame_history.pop()
                {
                    browser.revision = previous.revision;
                    browser.files = previous.files;
                    browser.preview = previous.preview;
                    browser.blame_scroll_to = Some(previous.line_number);
                }
            }
            Action::ToggleSubmodule(path) => {
                if self.expanded_submodules.remove(&path).is_none() {
                    self.loading_submodules.push(path.clone());
                    self.start_operation(GitOperation::LoadSubmoduleStatus(path));
                }
            }
            Action::ShowBlameCommit(commit_id) => {
                self.start_operation(GitOperation::ShowBlameCommit(commit_id));
            }
            Action::ShowBlameHistory(commit_id) => {
                self.start_operation(GitOperation::ShowBlameHistory(commit_id));
            }
            Action::OpenBlameHistory(commit_id) => {
                self.start_operation(GitOperation::OpenBlameHistory(commit_id));
            }
            Action::ExploreWorkingCopy => {
                self.start_operation(GitOperation::ExploreWorkingCopy);
            }
            Action::OpenGitBash => self.start_operation(GitOperation::OpenGitBash),
            Action::VisualizeHistory(revision) => {
                self.start_operation(GitOperation::VisualizeHistory(revision));
            }
            Action::ShowConflictBase(path) => {
                self.start_operation(GitOperation::ShowConflictBase(path));
            }
            Action::BlameFile { revision, file } => {
                if let Some(browser) = &mut self.file_browser {
                    browser.blame_history.clear();
                    browser.blame_scroll_to = None;
                }
                self.start_operation(GitOperation::BlameFile { revision, file });
            }
            Action::LoadTree(revision) => {
                if let Some(browser) = &mut self.file_browser {
                    browser.source = FileBrowserSource::Committed;
                    browser.files = None;
                    browser.working_files = None;
                    browser.preview = None;
                    browser.blame_history.clear();
                    browser.blame_scroll_to = None;
                }
                self.start_operation(GitOperation::LoadTree(revision));
            }
            Action::LoadWorkingTree => {
                if let Some(browser) = &mut self.file_browser {
                    browser.source = FileBrowserSource::WorkingTree;
                    browser.files = None;
                    browser.working_files = None;
                    browser.preview = None;
                    browser.blame_history.clear();
                    browser.blame_scroll_to = None;
                }
                self.start_operation(GitOperation::LoadWorkingTree);
            }
            Action::PreviewBlob { revision, file } => {
                if let Some(browser) = &mut self.file_browser {
                    browser.blame_history.clear();
                    browser.blame_scroll_to = None;
                }
                self.start_operation(GitOperation::PreviewBlob { revision, file });
            }
            Action::PreviewWorkingFile(path) => {
                if let Some(browser) = &mut self.file_browser {
                    browser.preview = None;
                }
                self.start_operation(GitOperation::PreviewWorkingFile(path));
            }
            Action::CancelOperation => {
                if let Some(cancellation) = &self.operation_cancellation {
                    cancellation.cancel();
                    self.status_message = "Cancelling Git operation...".to_owned();
                }
            }
            Action::RunTool(name) => self.start_gui_tool(&name),
            Action::Refresh => self.start_operation(GitOperation::Refresh),
            Action::SwitchBranch(branch) => {
                self.start_operation(GitOperation::SwitchBranch(branch));
            }
            Action::CreateBranch => {
                let tracking_start = if self.match_tracking_branch {
                    if self.remote_branches.contains(&self.selected_branch) {
                        Some(self.selected_branch.clone())
                    } else {
                        self.status_message =
                            "Select a remote-tracking branch before creating a matching branch."
                                .to_owned();
                        return;
                    }
                } else {
                    None
                };
                let branch = tracking_start
                    .as_deref()
                    .and_then(tracking_branch_name)
                    .map(str::to_owned)
                    .unwrap_or_else(|| self.branch_name.clone());
                self.start_operation(GitOperation::CreateBranch {
                    branch,
                    tracking_start,
                });
            }
            Action::MergeBranch(branch) => {
                self.start_operation(GitOperation::MergeBranch(branch));
            }
            Action::DeleteBranch(branch) => {
                self.confirmation = Some(Confirmation::DeleteBranch(branch));
            }
            Action::AskReset => {
                self.confirmation = Some(Confirmation::ResetHard);
            }
            Action::RenameBranch { old_name, new_name } => {
                self.start_operation(GitOperation::RenameBranch { old_name, new_name });
            }
            Action::AskDeleteRemoteBranches(branches) => {
                let merged_into = if self.delete_remote_merge_check {
                    self.delete_remote_merged_into
                        .clone()
                        .filter(|branch| self.branches.contains(branch))
                        .or_else(|| {
                            self.branches
                                .iter()
                                .find(|branch| **branch == self.head)
                                .or_else(|| self.branches.first())
                                .cloned()
                        })
                } else {
                    None
                };
                if self.delete_remote_merge_check && merged_into.is_none() {
                    self.status_message =
                        "A local branch is required for the merged-into safety check.".to_owned();
                    return;
                }
                self.confirmation = Some(Confirmation::DeleteRemoteBranches {
                    remote: self.selected_remote.clone(),
                    branches,
                    merged_into,
                });
            }
            Action::ShowDatabaseStatistics => {
                self.start_operation(GitOperation::ShowDatabaseStatistics);
            }
            Action::AskCompressDatabase => {
                self.confirmation = Some(Confirmation::CompressDatabase);
            }
            Action::VerifyDatabase => {
                self.start_operation(GitOperation::VerifyDatabase);
            }
            Action::AbortMerge => self.confirmation = Some(Confirmation::AbortMerge),
            Action::SelectFile {
                path,
                index_status,
                staged,
            } => {
                self.selected_files.clear();
                self.selected_files.insert((path.clone(), staged));
                self.selection_anchor = Some((path.clone(), staged));
                self.selection = Some(Selection::File {
                    path: path.clone(),
                    staged,
                    index_status,
                });
                self.selected_hunk = 0;
                self.selected_change = 0;
                self.selected_change_range = None;
                self.selected_change_anchor = None;
                self.request_selected_diff();
            }
            Action::ExtendFileSelection {
                path,
                index_status,
                staged,
                toggle,
            } => {
                if toggle {
                    let key = (path.clone(), staged);
                    if !self.selected_files.remove(&key) {
                        self.selected_files.insert(key);
                    }
                } else {
                    let statuses: Vec<_> = self
                        .file_list(staged)
                        .filter(|status| staged || is_status_visible(status, self.show_untracked))
                        .map(|status| status.path.clone())
                        .collect();
                    if let (Some(start), Some(end)) = (
                        self.selection_anchor
                            .as_ref()
                            .and_then(|(anchor, side)| (*side == staged).then_some(anchor))
                            .and_then(|anchor| {
                                statuses.iter().position(|candidate| candidate == anchor)
                            }),
                        statuses.iter().position(|candidate| candidate == &path),
                    ) {
                        self.selected_files
                            .retain(|(_, selected_staged)| *selected_staged != staged);
                        for selected_path in statuses[start.min(end)..=start.max(end)].iter() {
                            self.selected_files.insert((selected_path.clone(), staged));
                        }
                    } else {
                        self.selected_files.clear();
                        self.selected_files.insert((path.clone(), staged));
                        self.selection_anchor = Some((path.clone(), staged));
                    }
                }
                self.selection = Some(Selection::File {
                    path: path.clone(),
                    staged,
                    index_status,
                });
                self.selected_hunk = 0;
                self.selected_change = 0;
                self.selected_change_range = None;
                self.selected_change_anchor = None;
                self.request_selected_diff();
            }
            Action::SelectCommit(hash) => {
                self.selected_files.clear();
                self.selection_anchor = None;
                self.selection = Some(Selection::Commit(hash.clone()));
                self.selected_hunk = 0;
                self.selected_change = 0;
                self.request_selected_diff();
            }
            Action::SetDiffOptions {
                context_lines,
                whole_file,
                ignore_whitespace,
            } => {
                self.diff_context_lines = context_lines;
                self.diff_whole_file = whole_file;
                self.ignore_whitespace = ignore_whitespace;
                self.reload_selected_diff();
            }
            Action::CheckSpelling => {
                self.start_operation(GitOperation::CheckSpelling(self.commit_message.clone()));
            }
            Action::SetFileEncoding { path, encoding } => {
                if let Some(encoding) = encoding {
                    self.file_encoding_overrides.insert(path, encoding);
                } else {
                    self.file_encoding_overrides.remove(&path);
                }
                self.reload_selected_diff();
            }
            Action::ApplyHunk {
                path,
                hunk_index,
                unstage,
            } => {
                let options = self.current_diff_options();
                self.start_operation(GitOperation::ApplyHunk {
                    path,
                    hunk_index,
                    unstage,
                    options,
                });
            }
            Action::ApplyLine {
                path,
                change_index,
                expected_line,
                unstage,
            } => {
                let options = self.current_diff_options();
                self.start_operation(GitOperation::ApplyLine {
                    path,
                    change_index,
                    expected_line,
                    unstage,
                    options,
                });
            }
            Action::ApplyLines {
                path,
                changes,
                unstage,
            } => {
                let options = self.current_diff_options();
                self.start_operation(GitOperation::ApplyLines {
                    path,
                    changes,
                    unstage,
                    options,
                });
            }
            Action::AskRevertHunk { path, hunk_index } => {
                match diff_hunk_patch(&self.diff, hunk_index) {
                    Ok(expected_patch) => {
                        self.confirmation = Some(Confirmation::RevertHunk {
                            path,
                            hunk_index,
                            expected_patch,
                            options: self.current_diff_options(),
                        })
                    }
                    Err(error) => self.status_message = error.to_string(),
                }
            }
            Action::AskRevertLine {
                path,
                change_index,
                expected_line,
            } => {
                self.confirmation = Some(Confirmation::RevertLine {
                    path,
                    change_index,
                    expected_line,
                    options: self.current_diff_options(),
                });
            }
            Action::AskRevertLines { path, changes } => {
                self.confirmation = Some(Confirmation::RevertLines {
                    path,
                    changes,
                    options: self.current_diff_options(),
                });
            }
            Action::UndoLastRevert => {
                if let Some(undo) = self.last_revert.clone() {
                    self.start_operation(GitOperation::UndoRevert(undo));
                } else {
                    self.status_message = "There is no revert to undo in this tab.".to_owned();
                }
            }
            Action::Stage(path) => {
                let unmerged = self
                    .statuses
                    .iter()
                    .any(|status| status.path == path && status.is_unmerged());
                // A small local file read; Git itself still runs on the worker.
                if unmerged && self.repository.has_conflict_markers(&path).unwrap_or(false) {
                    self.confirmation = Some(Confirmation::StageWithMarkers(path));
                } else {
                    self.start_operation(GitOperation::Stage(path));
                }
            }
            Action::StageSelected(paths) => {
                let conflicted = paths.iter().any(|path| {
                    self.statuses
                        .iter()
                        .any(|status| status.path == *path && status.is_unmerged())
                });
                if conflicted {
                    self.confirmation = Some(Confirmation::StageSelectedWithConflicts(paths));
                } else if paths.len() == 1 {
                    self.execute(Action::Stage(paths[0].clone()));
                } else if !paths.is_empty() {
                    self.start_operation(GitOperation::StageSelected(paths));
                }
            }
            Action::Unstage(path) => self.start_operation(GitOperation::Unstage(path)),
            Action::UnstageSelected(paths) => {
                if paths.len() == 1 {
                    self.execute(Action::Unstage(paths[0].clone()));
                } else if !paths.is_empty() {
                    self.start_operation(GitOperation::UnstageSelected(paths));
                }
            }
            Action::StageAll => self.request_stage_all(),
            Action::UnstageAll => self.start_operation(GitOperation::UnstageAll),
            Action::AskDiscard(path) => {
                self.confirmation = Some(Confirmation::Discard(path));
            }
            Action::AskDiscardSelected(paths) => {
                if paths.len() == 1 {
                    self.confirmation = Some(Confirmation::Discard(paths[0].clone()));
                } else if !paths.is_empty() {
                    self.confirmation = Some(Confirmation::DiscardSelected(paths));
                }
            }
            Action::Commit => {
                let commit = Confirmation::Commit {
                    message: self.commit_message.clone(),
                    amend: self.amend,
                };
                match self.repository.warn_before_detached_commit() {
                    Ok(true) => self.confirmation = Some(commit),
                    Ok(false) => self.confirm(commit),
                    Err(error) => self.status_message = error.to_string(),
                }
            }
            Action::SignOff => {
                self.start_operation(GitOperation::SignOff(self.commit_message.clone()));
            }
            Action::Fetch => self.start_operation(GitOperation::Fetch {
                remote: self.selected_remote.clone(),
                prune: self.prune_on_fetch,
            }),
            Action::Pull => self.start_operation(GitOperation::Pull),
            Action::AddRemote { name, url } => {
                self.start_operation(GitOperation::AddRemote { name, url });
            }
            Action::AskRemoveRemote => {
                self.confirmation = Some(Confirmation::RemoveRemote(self.selected_remote.clone()));
            }
            Action::CreateTag {
                name,
                target,
                message,
                signed,
            } => {
                self.start_operation(GitOperation::CreateTag {
                    name,
                    target,
                    message,
                    signed,
                });
            }
            Action::AskDeleteTag(name) => {
                self.confirmation = Some(Confirmation::DeleteTag(name));
            }
            Action::LoadRemoteTags(remote) => {
                if let Some(draft) = &mut self.tag_draft {
                    draft.remote_tags = None;
                    draft.selected_remote_tag.clear();
                }
                self.start_operation(GitOperation::LoadRemoteTags(remote));
            }
            Action::AskPushTag { remote, name } => {
                self.confirmation = Some(Confirmation::PushTag { remote, name });
            }
            Action::AskDeleteRemoteTag { remote, name } => {
                self.confirmation = Some(Confirmation::DeleteRemoteTag { remote, name });
            }
            Action::AskPush => {
                self.confirmation = Some(Confirmation::Push {
                    remote: self.selected_remote.clone(),
                    branch: self.head.clone(),
                    set_upstream: self.upstream.is_none(),
                    force_with_lease: false,
                });
            }
            Action::AskResolveConflict { path, side } => {
                let index_only = self
                    .statuses
                    .iter()
                    .any(|status| status.path == path && status.is_submodule);
                self.confirmation = Some(Confirmation::ResolveConflict {
                    path,
                    side,
                    index_only,
                });
            }
            Action::AskRunMergeTool(path) => {
                self.confirmation = Some(Confirmation::RunMergeTool(path));
            }
        }
    }

    fn start_gui_tool(&mut self, name: &str) {
        let Some(tool) = self
            .gui_tools
            .iter()
            .find(|tool| tool.config.name == name)
            .cloned()
        else {
            self.status_message = format!("Git GUI tool '{name}' is no longer configured.");
            return;
        };
        let filename = self
            .selected_file()
            .map(|(path, _)| path.to_string_lossy().into_owned())
            .unwrap_or_default();
        if tool.config.needs_file && filename.is_empty() {
            self.status_message =
                format!("Running '{}' requires a selected file.", tool.display_name);
            return;
        }
        let current_branch = if self.head.starts_with("HEAD (") {
            String::new()
        } else {
            self.head.clone()
        };
        if tool.config.confirm
            || tool.config.arg_prompt.is_some()
            || tool.config.rev_prompt.is_some()
        {
            self.confirmation = Some(Confirmation::RunTool {
                tool,
                filename,
                current_branch,
                args: String::new(),
                revision: String::new(),
            });
        } else {
            self.run_gui_tool(tool, filename, current_branch, String::new(), String::new());
        }
    }

    fn run_gui_tool(
        &mut self,
        tool: ResolvedGuiTool,
        filename: String,
        current_branch: String,
        args: String,
        revision: String,
    ) {
        self.start_operation(GitOperation::RunTool {
            config: tool.config,
            display_name: tool.display_name,
            command: tool.command,
            filename,
            current_branch,
            args,
            revision,
        });
    }

    fn selected_file(&self) -> Option<(&PathBuf, bool)> {
        match self.selection.as_ref()? {
            Selection::File { path, staged, .. } => Some((path, *staged)),
            Selection::Commit(_) => None,
        }
    }

    fn select_change(&mut self, change: usize, hunk_index: usize, extend: bool) {
        self.selected_change = change;
        self.selected_hunk = hunk_index;
        if extend {
            let anchor = self.selected_change_anchor.unwrap_or(change);
            self.selected_change_anchor = Some(anchor);
            self.selected_change_range = Some((anchor.min(change), anchor.max(change)));
        } else {
            self.selected_change_anchor = Some(change);
            self.selected_change_range = None;
        }
        self.scroll_to_selected_change = true;
    }

    fn selected_changes(&self, total: usize) -> RangeInclusive<usize> {
        let (start, end) = self
            .selected_change_range
            .unwrap_or((self.selected_change, self.selected_change));
        start.min(total.saturating_sub(1))..=end.min(total.saturating_sub(1))
    }

    fn file_list(&self, staged: bool) -> impl Iterator<Item = &FileStatus> {
        self.statuses.iter().filter(move |status| {
            if staged {
                status.is_staged()
            } else {
                status.is_unstaged()
            }
        })
    }

    /// Keeps a file selected after a refresh, or advances to the file now at its position
    /// in the same list, as git-gui does after staging or discarding.
    fn refreshed_file_selection(
        &self,
        path: &Path,
        staged: bool,
        index: usize,
    ) -> Option<Selection> {
        let files: Vec<&FileStatus> = self.file_list(staged).collect();
        let status = files
            .iter()
            .find(|status| status.path == path)
            .or_else(|| files.get(index.min(files.len().checked_sub(1)?)))?;
        Some(Selection::File {
            path: status.path.clone(),
            staged,
            index_status: status.index_status,
        })
    }

    fn select_refreshed_file(&mut self, path: PathBuf, prefer_staged: bool) {
        let Some((index_status, is_staged, is_unstaged)) = self
            .statuses
            .iter()
            .find(|status| status.path == path)
            .map(|status| {
                (
                    status.index_status,
                    status.is_staged(),
                    status.is_unstaged(),
                )
            })
        else {
            return;
        };
        let staged = if prefer_staged && is_staged {
            true
        } else {
            !is_unstaged
        };
        self.execute(Action::SelectFile {
            path,
            index_status,
            staged,
        });
    }

    fn set_diff(&mut self, diff: String) {
        self.diff_receiver = None;
        self.diff = diff;
        self.diff_uses_textconv = false;
        self.diff_legacy_encoding = None;
        self.diff_revision = self.diff_revision.wrapping_add(1);
    }

    fn current_diff_options(&self) -> DiffOptions {
        DiffOptions {
            context_lines: self.diff_context_lines,
            whole_file: self.diff_whole_file,
            ignore_whitespace: self.ignore_whitespace,
        }
    }

    fn reload_selected_diff(&mut self) {
        self.selected_hunk = 0;
        self.selected_change = 0;
        self.selected_change_range = None;
        self.selected_change_anchor = None;
        self.request_selected_diff();
    }

    fn request_selected_diff(&mut self) {
        let Some(selection) = self.selection.clone() else {
            return;
        };
        let repository = self.repository.clone();
        let options = self.current_diff_options();
        let encoding_override = match &selection {
            Selection::File { path, .. } => self.file_encoding_overrides.get(path).cloned(),
            Selection::Commit(_) => None,
        };
        let (sender, receiver) = mpsc::channel();
        self.set_diff("Loading diff...".to_owned());
        self.diff_receiver = Some(receiver);
        thread::spawn(move || {
            let result = match selection {
                Selection::File {
                    path,
                    staged,
                    index_status,
                } => (|| -> io::Result<DiffData> {
                    let (uses_textconv, encoding) =
                        repository.diff_text_details(&path, encoding_override.as_deref())?;
                    let text = if index_status == '?' && !staged {
                        repository.untracked_diff_with_encoding(
                            &path,
                            options,
                            encoding_override.as_deref(),
                        )
                    } else {
                        repository.diff_with_encoding(
                            &path,
                            staged,
                            options,
                            encoding_override.as_deref(),
                        )
                    }?;
                    Ok(DiffData {
                        text,
                        uses_textconv,
                        legacy_encoding: (encoding != "UTF-8").then_some(encoding),
                    })
                })(),
                Selection::Commit(hash) => repository.commit_diff(&hash).map(|text| DiffData {
                    text,
                    uses_textconv: false,
                    legacy_encoding: None,
                }),
            };
            let _ = sender.send(result.map_err(|error| error.to_string()));
        });
    }

    fn poll_selected_diff(&mut self, context: &egui::Context) {
        match self.diff_receiver.as_ref().map(Receiver::try_recv) {
            Some(Ok(result)) => {
                match result {
                    Ok(data) => {
                        self.set_diff(data.text);
                        self.diff_uses_textconv = data.uses_textconv;
                        self.diff_legacy_encoding = data.legacy_encoding;
                    }
                    Err(error) => self.set_diff(error),
                }
                context.request_repaint();
            }
            Some(Err(TryRecvError::Disconnected)) => {
                self.set_diff("Diff worker stopped before returning a result.".to_owned());
                context.request_repaint();
            }
            Some(Err(TryRecvError::Empty)) => {
                context.request_repaint_after(Duration::from_millis(100));
            }
            None => {}
        }
    }

    fn reset_story_details(&mut self) {
        self.story_details = StoryDetailsState::Idle;
        self.story_details_receiver = None;
        self.show_story_details = false;
    }

    fn set_story_override(&mut self, story_override: Option<String>) {
        let next_story_id = story_override
            .clone()
            .or_else(|| story_id_from_branch(&self.head));
        let story_changed = next_story_id != self.story_id;
        self.story_override = story_override;
        self.story_id_input = self.story_override.clone().unwrap_or_default();
        if story_changed {
            self.reset_story_details();
            self.story_id = next_story_id;
            self.ado_organization = if self.story_id.is_some() {
                match self.repository.ado_organization() {
                    Ok(organization) => organization,
                    Err(error) => {
                        self.status_message = error.to_string();
                        None
                    }
                }
            } else {
                None
            };
        }
    }

    fn request_story_details(&mut self, context: egui::Context) {
        if matches!(self.story_details, StoryDetailsState::Loading) {
            return;
        }
        let (Some(story_id), Some(organization)) =
            (self.story_id.clone(), self.ado_organization.clone())
        else {
            self.story_details = StoryDetailsState::Error(
                "Story details require a supported branch and Azure DevOps remote.".to_owned(),
            );
            return;
        };
        let (sender, receiver) = mpsc::channel();
        self.story_details_receiver = Some(receiver);
        self.story_details = StoryDetailsState::Loading;
        thread::spawn(move || {
            let result = fetch_story_details(&story_id, &organization);
            let _ = sender.send(result);
            context.request_repaint();
        });
    }

    fn poll_story_details(&mut self, context: &egui::Context) {
        let result = self.story_details_receiver.as_ref().map(Receiver::try_recv);
        match result {
            Some(Ok(Ok(details))) => {
                self.story_details_receiver = None;
                self.story_details = StoryDetailsState::Ready(details);
            }
            Some(Ok(Err(error))) => {
                self.story_details_receiver = None;
                self.story_details = StoryDetailsState::Error(error);
            }
            Some(Err(TryRecvError::Disconnected)) => {
                self.story_details_receiver = None;
                self.story_details = StoryDetailsState::Error(
                    "Story details worker stopped before returning a result.".to_owned(),
                );
            }
            Some(Err(TryRecvError::Empty)) => {
                context.request_repaint_after(Duration::from_millis(100));
            }
            None => {}
        }
    }

    fn show_story_details_window(&mut self, context: &egui::Context) {
        if !self.show_story_details {
            return;
        }
        let Some(story_id) = self.story_id.as_deref() else {
            self.show_story_details = false;
            return;
        };
        let mut open = true;
        let mut retry = false;
        egui::Window::new(format!("Story {story_id} details"))
            .open(&mut open)
            .default_size([620.0, 480.0])
            .show(context, |ui| {
                if ui.button("Refresh").clicked() {
                    retry = true;
                }
                match &self.story_details {
                    StoryDetailsState::Idle => {
                        ui.label("Story details have not been requested.");
                    }
                    StoryDetailsState::Loading => {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label("Loading from Azure DevOps...");
                        });
                    }
                    StoryDetailsState::Ready(details) => {
                        ui.heading(&details.title);
                        ui.label(format!("{} | {}", details.id, details.state));
                        if ui.link("Open work item").clicked() {
                            if let Err(error) = open_repository_url(&self.repository, &details.url)
                            {
                                self.status_message = error.to_string();
                            }
                        }
                        ui.separator();
                        egui::ScrollArea::vertical().show(ui, |ui| {
                            ui.label(&details.description);
                        });
                    }
                    StoryDetailsState::Error(error) => {
                        ui.label(error);
                    }
                }
            });
        self.show_story_details = open;
        if retry {
            self.request_story_details(context.clone());
        }
    }

    fn show_tool_output_window(&mut self, context: &egui::Context) {
        let Some((title, output)) = self.tool_output.as_mut() else {
            return;
        };
        let mut open = true;
        egui::Window::new(format!("Tool: {title}"))
            .open(&mut open)
            .default_size([720.0, 420.0])
            .show(context, |ui| {
                ui.add(
                    egui::TextEdit::multiline(output)
                        .code_editor()
                        .desired_rows(20)
                        .desired_width(f32::INFINITY)
                        .interactive(false),
                );
            });
        if !open {
            self.tool_output = None;
        }
    }

    fn show_spelling_window(&mut self, context: &egui::Context) {
        let Some((original_message, issues)) = self.spelling_result.as_ref() else {
            return;
        };
        let original_message = original_message.clone();
        let issues = issues.clone();
        let mut open = true;
        let mut replacement = None;
        egui::Window::new("Commit Message Spelling")
            .open(&mut open)
            .default_width(420.0)
            .show(context, |ui| {
                if self.commit_message != original_message {
                    ui.label("The commit message changed. Run Check Spelling again before applying suggestions.");
                } else if issues.is_empty() {
                    ui.label("No spelling issues found.");
                } else {
                    for issue in &issues {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(format!("Line {}: {}", issue.line, issue.word));
                            if issue.suggestions.is_empty() {
                                ui.label("No suggestions");
                            } else {
                                for suggestion in issue.suggestions.iter().take(5) {
                                    if ui.button(suggestion).clicked() {
                                        replacement = Some((issue.clone(), suggestion.clone()));
                                    }
                                }
                            }
                        });
                    }
                }
            });
        if let Some((issue, suggestion)) = replacement {
            match replace_spelling_issue(&self.commit_message, &issue, &suggestion) {
                Ok(message) => {
                    self.commit_message = message;
                    self.status_message =
                        "Applied spelling suggestion; run Check Spelling again to verify."
                            .to_owned();
                    self.spelling_result = None;
                }
                Err(error) => {
                    self.status_message = error.to_string();
                    self.spelling_result = None;
                }
            }
        } else if !open {
            self.spelling_result = None;
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui) -> RepoTabUiResult {
        self.poll_branches(ui.ctx());
        self.poll_commits(ui.ctx());
        self.poll_selected_diff(ui.ctx());
        if self.worktrees_expanded && matches!(&self.worktrees_state, WorktreesState::Idle) {
            self.request_worktrees(ui.ctx().clone());
        }
        self.poll_worktrees(ui.ctx());
        let busy = self.operation_running();
        let mut actions = Vec::new();
        let mut open_worktree = None;
        let mut open_submodule = None;
        let mut open_add_tool = false;
        let mut open_remove_tool = false;
        let mut worktrees_expanded_changed = false;
        let mut request_worktrees = false;
        let mut request_story_details = false;
        let mut story_override_change = None;
        let mut story_assignment_error = None;
        egui::Panel::top("repository-toolbar")
            .resizable(false)
            .show(ui, |ui| {
                let repository_heading = format!("Repository: {}", self.repository.root().display());
                ui.add(egui::Label::new(&repository_heading).truncate())
                    .on_hover_text(repository_heading);
                ui.horizontal_wrapped(|ui| {
                    let branch_heading = format!("Current Branch: {}", self.head);
                    ui.add(egui::Label::new(&branch_heading).truncate())
                        .on_hover_text(branch_heading);
                    if let (Some(story_id), Some(organization)) =
                        (&self.story_id, &self.ado_organization)
                    {
                        let story_url =
                            format!("{organization}/_workitems/edit/{story_id}");
                        let story_link = ui.link(format!("Story {story_id}"));
                        if story_link.clicked() {
                            if let Err(error) =
                                open_repository_url(&self.repository, &story_url)
                            {
                                self.status_message = error.to_string();
                            }
                        }
                        if ui.button("Details").clicked() {
                            request_story_details = true;
                        }
                    }
                    ui.menu_button("Story", |ui| {
                    ui.add_sized(
                        [96.0, 26.0],
                        egui::TextEdit::singleline(&mut self.story_id_input).hint_text("Story ID"),
                    );
                    if ui.button("Assign").clicked() {
                        let story_id = self.story_id_input.trim().to_owned();
                        if is_valid_story_id(&story_id) {
                            story_override_change = Some(Some(story_id));
                        } else {
                            story_assignment_error = Some(
                                "Enter a positive story ID without leading zeroes.".to_owned(),
                            );
                        }
                    }
                    if self.story_override.is_some() && ui.button("Auto").clicked() {
                        story_override_change = Some(None);
                    }
                    });
                    ui.separator();
                    let menu = gui_tool_menu(&self.gui_tools);
                    let has_file = self.selected_file().is_some();
                    ui.add_enabled_ui(!busy, |ui| {
                        ui.menu_button("Tools", |ui| {
                            render_gui_tool_menu(
                                ui,
                                &menu,
                                &self.gui_tools,
                                has_file,
                                &mut actions,
                            );
                            if !menu.children.is_empty() {
                                ui.separator();
                            }
                            if ui.button("Add Tool...").clicked() {
                                open_add_tool = true;
                                ui.close();
                            }
                            if ui
                                .add_enabled(
                                    !self.gui_tools.is_empty()
                                        && self.branches_receiver.is_none(),
                                    egui::Button::new("Remove Tool..."),
                                )
                                .clicked()
                            {
                                open_remove_tool = true;
                                ui.close();
                            }
                        });
                    });
                    egui::menu::MenuButton::new("Remote")
                        .config(egui::menu::MenuConfig::new().close_behavior(
                            egui::PopupCloseBehavior::CloseOnClickOutside,
                        ))
                        .ui(ui, |ui| {
                        ui.vertical(|ui| {
                            if ui
                                .add_enabled(!busy, egui::Button::new("Add Remote..."))
                                .clicked()
                            {
                                self.remote_draft = Some(RemoteDraft::default());
                                ui.close();
                            }
                            if self.remotes.is_empty() {
                                ui.label("No remotes configured.");
                                return;
                            }
                            ui.label("Remote");
                            ui.add_enabled_ui(!busy, |ui| {
                                ui.menu_button(self.selected_remote.clone(), |ui| {
                                        for remote in &self.remotes {
                                            ui.selectable_value(
                                                &mut self.selected_remote,
                                                remote.clone(),
                                                remote,
                                            );
                                        }
                                    });
                                ui.checkbox(&mut self.prune_on_fetch, "Prune");
                            });
                            let remote_selected =
                                !busy && self.remotes.contains(&self.selected_remote);
                            if ui
                                .add_enabled(
                                    remote_selected,
                                    egui::Button::new("Remove Remote..."),
                                )
                                .clicked()
                            {
                                actions.push(Action::AskRemoveRemote);
                                ui.close();
                            }
                            if ui
                                .add_enabled(remote_selected, egui::Button::new("Fetch"))
                                .clicked()
                            {
                                actions.push(Action::Fetch);
                                ui.close();
                            }
                            let can_pull = !busy
                                && !self.merge_in_progress
                                && self
                                    .upstream
                                    .as_ref()
                                    .is_some_and(|upstream| !upstream.gone);
                            if ui
                                .add_enabled(
                                    can_pull,
                                    egui::Button::new("Pull (fast-forward)"),
                                )
                                .clicked()
                            {
                                actions.push(Action::Pull);
                                ui.close();
                            }
                            let can_push = remote_selected
                                && !self.merge_in_progress
                                && !self.head.is_empty()
                                && !self.head.starts_with("HEAD (");
                            if ui
                                .add_enabled(can_push, egui::Button::new("Push"))
                                .clicked()
                            {
                                actions.push(Action::AskPush);
                                ui.close();
                            }
                            ui.separator();
                            ui.label("Delete tracked remote branches");
                            let prefix = format!("refs/remotes/{}/", self.selected_remote);
                            let available: Vec<_> = self
                                .remote_branches
                                .iter()
                                .filter(|branch| branch.starts_with(&prefix))
                                .cloned()
                                .collect();
                            self.selected_remote_branches
                                .retain(|branch| available.contains(branch));
                            for branch in &available {
                                let mut selected =
                                    self.selected_remote_branches.contains(branch);
                                if ui
                                    .checkbox(
                                        &mut selected,
                                        branch
                                            .strip_prefix(&prefix)
                                            .unwrap_or(branch.as_str()),
                                    )
                                    .changed()
                                {
                                    if selected {
                                        self.selected_remote_branches.insert(branch.clone());
                                    } else {
                                        self.selected_remote_branches.remove(branch);
                                    }
                                }
                            }
                            ui.checkbox(
                                &mut self.delete_remote_merge_check,
                                "Delete only if merged into:",
                            );
                            if self.delete_remote_merge_check {
                                if self.delete_remote_merged_into.is_none() {
                                    self.delete_remote_merged_into = self
                                        .branches
                                        .iter()
                                        .find(|branch| **branch == self.head)
                                        .or_else(|| self.branches.first())
                                        .cloned();
                                }
                                if let Some(selected) = self.delete_remote_merged_into.as_mut() {
                                    egui::ComboBox::from_id_salt("delete-remote-merged-into")
                                        .selected_text(selected.clone())
                                        .show_ui(ui, |ui| {
                                            for branch in &self.branches {
                                                ui.selectable_value(
                                                    selected,
                                                    branch.clone(),
                                                    branch,
                                                );
                                            }
                                        });
                                } else {
                                    ui.label("No local branch available");
                                }
                            } else {
                                ui.label("Always (do not perform merge checks)");
                            }
                            if ui
                                .add_enabled(
                                    remote_selected
                                        && !self.selected_remote_branches.is_empty()
                                        && (!self.delete_remote_merge_check
                                            || self
                                                .delete_remote_merged_into
                                                .as_ref()
                                                .is_some_and(|branch| {
                                                    self.branches.contains(branch)
                                                })),
                                    egui::Button::new("Delete Selected Remote Branches..."),
                                )
                                .clicked()
                            {
                                actions.push(Action::AskDeleteRemoteBranches(
                                    self.selected_remote_branches.iter().cloned().collect(),
                                ));
                                ui.close();
                            }
                            ui.label(upstream_summary(self.upstream.as_ref()));
                        });
                    });
                    egui::menu::MenuButton::new("Branch")
                        .config(egui::menu::MenuConfig::new().close_behavior(
                            egui::PopupCloseBehavior::CloseOnClickOutside,
                        ))
                        .ui(ui, |ui| {
                    ui.add_enabled_ui(self.branches_receiver.is_none(), |ui| {
                        ui.menu_button(self.selected_branch_label(), |ui| {
                                for branch in &self.branches {
                                    if ui
                                        .selectable_label(self.selected_branch == *branch, branch)
                                        .clicked()
                                    {
                                        self.selected_branch = branch.clone();
                                    }
                                }
                                for branch in &self.remote_branches {
                                    let label = format!(
                                        "{} (remote)",
                                        branch.strip_prefix("refs/remotes/").unwrap_or(branch)
                                    );
                                    if ui
                                        .selectable_label(self.selected_branch == *branch, label)
                                        .clicked()
                                    {
                                        self.selected_branch = branch.clone();
                                        if self.match_tracking_branch
                                            && let Some(name) = tracking_branch_name(branch)
                                        {
                                            self.branch_name = name.to_owned();
                                        }
                                    }
                                }
                            });
                    });
                    if self.branches_receiver.is_some() {
                        ui.spinner();
                    }
                    let is_other_branch = !busy
                        && !self.selected_branch.is_empty()
                        && self.selected_branch != self.head
                        && self.branches_receiver.is_none()
                        && !self.merge_in_progress;
                    let is_local_branch =
                        is_other_branch && self.branches.contains(&self.selected_branch);
                    let can_rename_branch = !busy
                        && !self.merge_in_progress
                        && self.branches.contains(&self.selected_branch);
                    let is_mergeable_branch = is_other_branch
                        && (self.branches.contains(&self.selected_branch)
                            || self.remote_branches.contains(&self.selected_branch));
                    if ui.add_enabled(!busy, egui::Button::new("Tags...")).clicked() {
                        self.tag_draft = Some(TagDraft {
                            remote: self.selected_remote.clone(),
                            ..TagDraft::default()
                        });
                        ui.close();
                    }
                    if ui.add_enabled(!busy, egui::Button::new("Browse Files...")).clicked() {
                        let revision = match &self.selection {
                            Some(Selection::Commit(hash)) => hash.clone(),
                            _ => "HEAD".to_owned(),
                        };
                        self.file_browser = Some(FileBrowser {
                            source: FileBrowserSource::Committed,
                            revision: revision.clone(),
                            filter: String::new(),
                            files: None,
                            working_files: None,
                            preview: None,
                            blame_history: Vec::new(),
                            blame_scroll_to: None,
                        });
                        actions.push(Action::LoadTree(revision));
                        ui.close();
                    }
                    if ui
                        .add_enabled(is_local_branch, egui::Button::new("Switch"))
                        .clicked()
                    {
                        actions.push(Action::SwitchBranch(self.selected_branch.clone()));
                        ui.close();
                    }
                    ui.add_enabled_ui(!busy, |ui| {
                        if ui
                            .checkbox(
                                &mut self.match_tracking_branch,
                                "Match selected tracking branch",
                            )
                            .changed()
                            && self.match_tracking_branch
                            && let Some(name) = tracking_branch_name(&self.selected_branch)
                        {
                            self.branch_name = name.to_owned();
                        }
                        ui.add_sized(
                            [190.0, 26.0],
                            egui::TextEdit::singleline(&mut self.branch_name)
                                .hint_text("New branch name"),
                        );
                    });
                    if ui
                        .add_enabled(
                            !busy && !self.branch_name.trim().is_empty() && !self.merge_in_progress,
                            egui::Button::new("Create & Switch"),
                        )
                        .clicked()
                    {
                        actions.push(Action::CreateBranch);
                        ui.close();
                    }
                    if ui
                        .add_enabled(is_mergeable_branch, egui::Button::new("Merge"))
                        .clicked()
                    {
                        actions.push(Action::MergeBranch(self.selected_branch.clone()));
                        ui.close();
                    }
                    if ui
                        .add_enabled(is_local_branch, egui::Button::new("Delete"))
                        .clicked()
                    {
                        actions.push(Action::DeleteBranch(self.selected_branch.clone()));
                        ui.close();
                    }
                    if ui
                        .add_enabled(
                            !busy && !self.amend && !self.merge_in_progress,
                            egui::Button::new("Reset..."),
                        )
                        .clicked()
                    {
                        actions.push(Action::AskReset);
                        ui.close();
                    }
                    if self.rename_branch_name.is_empty()
                        && !self.selected_branch.is_empty()
                        && self.branches.contains(&self.selected_branch)
                    {
                        self.rename_branch_name = self.selected_branch.clone();
                    }
                    ui.horizontal(|ui| {
                        ui.add_sized(
                            [170.0, 26.0],
                            egui::TextEdit::singleline(&mut self.rename_branch_name)
                                .hint_text("Rename selected branch"),
                        );
                        if ui
                            .add_enabled(
                                can_rename_branch
                                    && !self.rename_branch_name.trim().is_empty()
                                    && self.rename_branch_name.trim()
                                        != self.selected_branch,
                                egui::Button::new("Rename"),
                            )
                            .clicked()
                        {
                            actions.push(Action::RenameBranch {
                                old_name: self.selected_branch.clone(),
                                new_name: self.rename_branch_name.trim().to_owned(),
                            });
                            self.rename_branch_name.clear();
                            ui.close();
                        }
                    });
                    if ui
                        .add_enabled(
                            !busy && self.merge_in_progress,
                            egui::Button::new("Abort Merge"),
                        )
                        .clicked()
                    {
                        actions.push(Action::AbortMerge);
                        ui.close();
                    }
                    if ui
                        .add_enabled(!busy, egui::Button::new("Refresh"))
                        .clicked()
                    {
                        actions.push(Action::Refresh);
                        ui.close();
                    }
                    });
                    if ui.button("History...").clicked() {
                        self.show_history = true;
                    }
                    if ui.button("Worktrees...").clicked() {
                        self.worktrees_expanded = !self.worktrees_expanded;
                        worktrees_expanded_changed = true;
                    }
                    if busy {
                        ui.spinner();
                        if let Some(cancellation) = &self.operation_cancellation {
                            let cancelling = cancellation.is_cancelled();
                            ui.label(if cancelling { "Cancelling Git..." } else { "Running Git..." });
                            if ui
                                .add_enabled(!cancelling, egui::Button::new("Cancel"))
                                .on_hover_text(
                                    "Stop Git and its helpers. Already-applied changes are not undone.",
                                )
                                .clicked()
                            {
                                actions.push(Action::CancelOperation);
                            }
                        } else {
                            ui.label("Running Git...");
                        }
                    }
                });
            });

        egui::Panel::bottom("repository-status")
            .resizable(false)
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(format!(
                        "{} | {} staged, {} unstaged",
                        self.head,
                        self.statuses
                            .iter()
                            .filter(|status| status.is_staged())
                            .count(),
                        self.statuses
                            .iter()
                            .filter(|status| {
                                status.is_unstaged()
                                    && is_status_visible(status, self.show_untracked)
                            })
                            .count()
                    ));
                    if !self.status_message.is_empty() {
                        ui.separator();
                        ui.label(&self.status_message);
                    }
                });
            });

        let file_column = file_column_size(
            ui.available_width(),
            self.measure_file_column_content_width(ui),
        );
        let file_column_id = ui
            .scope_id()
            .with(("changes-panel", self.repository.root()));
        let file_column_resize_id = file_column_id.with("__resize");
        if let Some(response) = ui.ctx().read_response(file_column_resize_id) {
            if response.dragged() || response.drag_stopped() {
                self.file_column_pinned = true;
            }
            if response.double_clicked() {
                self.file_column_pinned = false;
            }
        }
        if self.autosize_file_lists
            && !self.file_column_pinned
            && let Some(mut state) =
                egui::containers::panel::PanelState::load(ui.ctx(), file_column_id)
            && (state.outer_rect.width() - file_column.default_width).abs() > 8.0
        {
            state.outer_rect.max.x = state.outer_rect.min.x + file_column.default_width;
            ui.ctx()
                .data_mut(|data| data.insert_persisted(file_column_id, state));
        }

        egui::Panel::left(("changes-panel", self.repository.root()))
            .resizable(true)
            .default_size(file_column.default_width)
            .min_size(file_column.min_width)
            .max_size(file_column.max_width)
            .show(ui, |ui| {
                egui::Panel::bottom("file-actions")
                    .resizable(false)
                    .show(ui, |ui| {
                        let selected_unstaged: Vec<_> = self
                            .selected_files
                            .iter()
                            .filter(|(_, staged)| !staged)
                            .map(|(path, _)| path.clone())
                            .collect();
                        let selected_staged: Vec<_> = self
                            .selected_files
                            .iter()
                            .filter(|(_, staged)| *staged)
                            .map(|(path, _)| path.clone())
                            .collect();
                        ui.add_enabled_ui(!busy, |ui| {
                            ui.horizontal(|ui| {
                                if ui
                                    .add_enabled(
                                        !selected_unstaged.is_empty(),
                                        egui::Button::new("Stage"),
                                    )
                                    .clicked()
                                {
                                    actions.push(Action::StageSelected(selected_unstaged.clone()));
                                }
                                if ui
                                    .add_enabled(
                                        !selected_staged.is_empty(),
                                        egui::Button::new("Unstage"),
                                    )
                                    .clicked()
                                {
                                    actions.push(Action::UnstageSelected(selected_staged.clone()));
                                }
                                if ui.button("Stage All").clicked() {
                                    actions.push(Action::StageAll);
                                }
                            });
                            ui.horizontal(|ui| {
                                if ui.button("Unstage All").clicked() {
                                    actions.push(Action::UnstageAll);
                                }
                                if ui
                                    .add_enabled(
                                        !selected_unstaged.is_empty(),
                                        egui::Button::new("Discard"),
                                    )
                                    .clicked()
                                {
                                    actions.push(Action::AskDiscardSelected(
                                        selected_unstaged.clone(),
                                    ));
                                }
                            })
                        });
                    });
                let unstaged_count = self
                    .file_list(false)
                    .filter(|status| is_status_visible(status, self.show_untracked))
                    .count();
                let staged_count = self.file_list(true).count();
                let counts = (unstaged_count, staged_count);
                let available_height = ui.available_height();
                let body_row_height = ui.text_style_height(&egui::TextStyle::Button) + 2.0;
                let header_height = ui.text_style_height(&egui::TextStyle::Body)
                    + ui.spacing().item_spacing.y
                    + 6.0;
                let split = file_list_split(
                    available_height,
                    counts.0,
                    counts.1,
                    body_row_height,
                    header_height,
                );
                let panel_id = ui
                    .scope_id()
                    .with(("unstaged-pane", self.repository.root()));
                let resize_id = panel_id.with("__resize");
                if let Some(response) = ui.ctx().read_response(resize_id) {
                    if response.dragged() {
                        self.file_list_split_pinned = true;
                    }
                    if response.double_clicked() {
                        self.file_list_split_pinned = false;
                        self.file_list_split_counts = None;
                    }
                }
                if self.autosize_file_lists
                    && !self.file_list_split_pinned
                    && self.file_list_split_counts != Some(counts)
                {
                    if let Some(mut state) =
                        egui::containers::panel::PanelState::load(ui.ctx(), panel_id)
                    {
                        state.outer_rect.max.y = state.outer_rect.min.y + split.default_height;
                        ui.ctx()
                            .data_mut(|data| data.insert_persisted(panel_id, state));
                    }
                }
                self.file_list_split_counts = Some(counts);
                let mut focused_file_list = None;
                let unstaged_focused = egui::Panel::top(("unstaged-pane", self.repository.root()))
                    .resizable(true)
                    .default_size(split.default_height)
                    .min_size(split.min_height)
                    .max_size(split.max_height)
                    .show(ui, |ui| self.show_file_list(ui, false, &mut actions))
                    .inner;
                if unstaged_focused {
                    focused_file_list = Some(false);
                }
                let staged_focused = egui::CentralPanel::default()
                    .show(ui, |ui| self.show_file_list(ui, true, &mut actions))
                    .inner;
                if staged_focused {
                    focused_file_list = Some(true);
                }
                self.file_list_focus = focused_file_list;
            });

        let commit_header_height = ui
            .spacing()
            .interact_size
            .y
            .max(ui.text_style_height(&egui::TextStyle::Body));
        let commit_min_height = 6.0 * (commit_header_height + ui.spacing().item_spacing.y) + 8.0;
        egui::Panel::bottom("commit-panel")
            .resizable(true)
            .default_size(190.0_f32.max(commit_min_height))
            .min_size(commit_min_height)
            .max_size((ui.available_height() * 0.6).max(commit_min_height))
            .show(ui, |ui| {
                ui.add_enabled_ui(!busy, |ui| {
                    ui.horizontal_top(|ui| {
                        ui.vertical(|ui| {
                            let action_font =
                                egui::TextStyle::Button.resolve(ui.style());
                            let action_width = ["Rescan", "Stage Changed", "Sign Off", "Commit", "Push"]
                                .into_iter()
                                .map(|label| {
                                    ui.painter()
                                        .layout_no_wrap(
                                            label.to_owned(),
                                            action_font.clone(),
                                            ui.visuals().text_color(),
                                        )
                                        .size()
                                        .x
                                })
                                .fold(0.0_f32, f32::max)
                                + 2.0 * ui.spacing().button_padding.x
                                + 8.0;
                            ui.set_width(action_width.max(105.0));
                            ui.allocate_space(egui::vec2(0.0, commit_header_height));
                            let button_size = [ui.available_width(), ui.spacing().interact_size.y];
                            if ui
                                .add_sized(button_size, egui::Button::new("Rescan"))
                                .clicked()
                            {
                                actions.push(Action::Refresh);
                            }
                            if ui
                                .add_sized(button_size, egui::Button::new("Stage Changed"))
                                .clicked()
                            {
                                actions.push(Action::StageAll);
                            }
                            if ui
                                .add_sized(button_size, egui::Button::new("Sign Off"))
                                .on_hover_text("Append Signed-off-by (Ctrl+S)")
                                .clicked()
                            {
                                actions.push(Action::SignOff);
                            }
                            let unresolved = self.statuses.iter().any(FileStatus::is_unmerged);
                            let can_commit = !unresolved
                                && (self.statuses.iter().any(FileStatus::is_staged)
                                    || self.merge_in_progress
                                    || (self.amend && !self.commits.is_empty()));
                            if ui
                                .add_enabled_ui(can_commit, |ui| {
                                    ui.add_sized(button_size, egui::Button::new("Commit"))
                                })
                                .inner
                                .clicked()
                            {
                                actions.push(Action::Commit);
                            }
                            let can_push = self.remotes.contains(&self.selected_remote)
                                && !self.merge_in_progress
                                && !self.head.is_empty()
                                && !self.head.starts_with("HEAD (");
                            if ui
                                .add_enabled_ui(can_push, |ui| {
                                    ui.add_sized(button_size, egui::Button::new("Push"))
                                })
                                .inner
                                .clicked()
                            {
                                actions.push(Action::AskPush);
                            }
                            if unresolved {
                                ui.label("Resolve conflicts first");
                            }
                        });
                        ui.vertical(|ui| {
                            ui.horizontal(|ui| {
                                ui.set_min_height(commit_header_height);
                                let base_label = if self.merge_in_progress {
                                    "Merge Commit Message:"
                                } else if self.amend {
                                    if self.head_commit_id.is_none()
                                        && self.commits.len() <= 1
                                        && self.commits_receiver.is_none()
                                    {
                                        "Amended Initial Commit Message:"
                                    } else {
                                        "Amended Commit Message:"
                                    }
                                } else {
                                    "Commit Message:"
                                };
                                let label = if self.amend
                                    && let Some(author) = self.amend_author.as_deref()
                                {
                                    format!("{base_label}   Author: {author}")
                                } else {
                                    base_label.to_owned()
                                };
                                ui.label(label);
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if ui.add_enabled(!busy, egui::Button::new("Check Spelling"))
                                            .on_hover_text("Check the commit message with Aspell (git gui.spellingdictionary).")
                                            .clicked()
                                        {
                                            actions.push(Action::CheckSpelling);
                                        }
                                        ui.add_enabled_ui(!self.merge_in_progress, |ui| {
                                            let mut amend = self.amend;
                                            if ui                                            .checkbox(&mut amend, "Amend Last Commit")
                                            .on_hover_text("Load the previous commit message. Uncheck to restore your new-commit draft.").changed() {
                                                actions.push(Action::SetAmend(amend));
                                            }
                                        });
                                    },
                                );
                            });
                            commit_message_editor(
                                ui,
                                &mut self.commit_message,
                                self.repository.root(),
                                self.commit_message_width,
                                &self.commit_comment_prefix,
                            );
                        });
                    });
                });
            });

        let mut activity_open = self.show_history || self.worktrees_expanded;
        egui::Window::new("History and Worktrees")
            .id(egui::Id::unique((
                "repository-activity",
                self.repository.root(),
            )))
            .open(&mut activity_open)
            .default_size([760.0, 420.0])
            .vscroll(true)
            .show(ui.ctx(), |ui| {
                if self.worktrees_expanded {
                    match &self.worktrees_state {
                        WorktreesState::Idle => {}
                        WorktreesState::Loading => {
                            ui.horizontal(|ui| {
                                ui.spinner();
                                ui.label("Loading worktrees...");
                            });
                        }
                        WorktreesState::Loaded => {
                            ui.indent("worktree-items", |ui| {
                                for worktree in &self.worktrees {
                                    let current = worktree.path == self.repository.root();
                                    let branch = worktree.branch.as_deref().unwrap_or(
                                        if worktree.detached {
                                            "detached HEAD"
                                        } else {
                                            "bare"
                                        },
                                    );
                                    let mut label =
                                        format!("{}  [{}]", worktree.path.display(), branch);
                                    if worktree.locked {
                                        label.push_str("  (locked)");
                                    }
                                    if worktree.prunable {
                                        label.push_str("  (prunable)");
                                    }
                                    if current {
                                        ui.strong(label);
                                    } else if worktree.bare {
                                        ui.add_enabled(false, egui::Button::new(label));
                                    } else if ui.selectable_label(false, label).clicked() {
                                        open_worktree = Some(worktree.path.clone());
                                    }
                                }
                            });
                        }
                        WorktreesState::Error(error) => {
                            ui.label(error);
                            if ui.button("Retry").clicked() {
                                request_worktrees = true;
                            }
                        }
                    }
                }
                ui.separator();
                ui.horizontal(|ui| {
                    if self.commits_receiver.is_some() {
                        ui.heading("Recent Commits");
                        ui.spinner();
                    } else {
                        ui.heading(format!("Recent Commits ({})", self.commits.len()));
                    }
                });
                egui::ScrollArea::vertical()
                    .id_salt("history")
                    .max_height(320.0)
                    .show(ui, |ui| {
                        for commit in &self.commits {
                            let label = format!(
                                "{}  {}  {}  ({})",
                                commit.short_hash, commit.date, commit.subject, commit.author
                            );
                            if ui
                                .selectable_label(
                                    matches!(
                                        &self.selection,
                                        Some(Selection::Commit(hash)) if hash == &commit.hash
                                    ),
                                    label,
                                )
                                .clicked()
                            {
                                actions.push(Action::SelectCommit(commit.hash.clone()));
                            }
                        }
                    });
            });
        if !activity_open {
            self.show_history = false;
            if self.worktrees_expanded {
                self.worktrees_expanded = false;
                worktrees_expanded_changed = true;
            }
        }

        let mut pending_change_selection = None;
        egui::CentralPanel::default()
            .frame(egui::Frame::central_panel(ui.style()).fill(egui::Color32::WHITE))
            .show(ui, |ui| {
                let selected_file = match self.selection.as_ref() {
                    Some(Selection::File {
                        path,
                        staged,
                        index_status,
                    }) => Some((path.clone(), *staged, *index_status)),
                    _ => None,
                };
                let diff_snapshot = self.diff.clone();
                let all_rows = diff_display_lines(&diff_snapshot);
                let changed_lines = diff_change_lines(&all_rows);
                let hunk_count = diff_hunk_count(&self.diff);
                let change_count = changed_lines.len();
                if let Some((path, staged, _)) = selected_file.as_ref() {
                    let status = self.statuses.iter().find(|status| status.path == *path);
                    let status_label = status.map_or_else(
                        || {
                            if *staged {
                                "Staged for commit".to_owned()
                            } else {
                                "Modified, not staged".to_owned()
                            }
                        },
                        |status| file_status_description(status, *staged),
                    );
                    egui::Frame::new()
                        .fill(egui::Color32::from_rgb(255, 215, 0))
                        .inner_margin(egui::Margin::symmetric(5, 2))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if ui
                                            .add_enabled(
                                                self.selected_change + 1 < change_count,
                                                egui::Button::new("Next Change"),
                                            )
                                            .clicked()
                                        {
                                            self.selected_change += 1;
                                            self.selected_hunk =
                                                hunk_for_change(&all_rows, self.selected_change);
                                            self.scroll_to_selected_change = true;
                                        }
                                        if ui
                                            .add_enabled(
                                                self.selected_change > 0,
                                                egui::Button::new("Previous Change"),
                                            )
                                            .clicked()
                                        {
                                            self.selected_change -= 1;
                                            self.selected_hunk =
                                                hunk_for_change(&all_rows, self.selected_change);
                                            self.scroll_to_selected_change = true;
                                        }
                                        ui.with_layout(
                                            egui::Layout::left_to_right(egui::Align::Center),
                                            |ui| {
                                                let status_width =
                                                    155.0_f32.min(ui.available_width() * 0.4);
                                                ui.add_sized(
                                                    [status_width, ui.spacing().interact_size.y],
                                                    egui::Label::new(
                                                        egui::RichText::new(status_label)
                                                            .color(egui::Color32::BLACK),
                                                    )
                                                    .truncate(),
                                                );
                                                ui.label(
                                                    egui::RichText::new("File:")
                                                        .color(egui::Color32::BLACK),
                                                );
                                                let ado_file_url = self
                                                    .ado_repository_web_url
                                                    .as_deref()
                                                    .and_then(|base| {
                                                        ado_file_web_url(
                                                            base,
                                                            &self.head,
                                                            self.head_commit_id.as_deref(),
                                                            path,
                                                        )
                                                    });
                                                if let Some(action) = file_path_header_with_actions(
                                                    ui,
                                                    self.repository.root(),
                                                    path,
                                                    ado_file_url.as_deref(),
                                                ) {
                                                    match action {
                                                        FileHeaderAction::OpenLocal(target) => {
                                                            if let Err(error) =
                                                                open_local_file_path(&target)
                                                            {
                                                                self.status_message =
                                                                    error.to_string();
                                                            }
                                                        }
                                                        FileHeaderAction::OpenAdo(url) => {
                                                            if let Err(error) = open_repository_url(
                                                                &self.repository,
                                                                &url,
                                                            ) {
                                                                self.status_message =
                                                                    error.to_string();
                                                            }
                                                        }
                                                    }
                                                }
                                            },
                                        );
                                    },
                                );
                            });
                        });
                }
                let mut context_lines = self.diff_context_lines;
                let mut diff_whole_file = self.diff_whole_file;
                let mut ignore_whitespace = self.ignore_whitespace;
                let mut diff_options_changed = false;
                let mut selected_encoding = selected_file
                    .as_ref()
                    .and_then(|(path, _, _)| self.file_encoding_overrides.get(path))
                    .cloned();
                let mut file_encoding_changed = false;
                ui.horizontal_wrapped(|ui| {
                    ui.add_enabled_ui(selected_file.is_some(), |ui| {
                        egui::ComboBox::from_id_salt("diff-context-lines")
                            .selected_text(format!("Context: {}", context_lines))
                            .show_ui(ui, |ui| {
                                for value in [0u8, 1, 3, 5, 10] {
                                    if ui
                                        .selectable_value(
                                            &mut context_lines,
                                            value,
                                            value.to_string(),
                                        )
                                        .changed()
                                    {
                                        diff_options_changed = true;
                                    }
                                }
                            });
                        if ui
                            .checkbox(&mut diff_whole_file, "Entire file")
                            .on_hover_text("Always show entire file in diff")
                            .changed()
                        {
                            diff_options_changed = true;
                        }
                        if ui
                            .checkbox(&mut ignore_whitespace, "Ignore whitespace")
                            .changed()
                        {
                            diff_options_changed = true;
                        }
                        egui::ComboBox::from_id_salt("diff-file-encoding")
                            .selected_text(selected_encoding.as_deref().unwrap_or("Encoding: Default"))
                            .show_ui(ui, |ui| {
                                if ui.selectable_value(&mut selected_encoding, None, "Default (Git/config)").changed() {
                                    file_encoding_changed = true;
                                }
                                for encoding in ["UTF-8", "windows-1252", "windows-1255", "Shift_JIS", "ISO-8859-1"] {
                                    if ui.selectable_value(&mut selected_encoding, Some(encoding.to_owned()), encoding).changed() {
                                        file_encoding_changed = true;
                                    }
                                }
                            });
                    });
                });
                if diff_options_changed {
                    actions.push(Action::SetDiffOptions {
                        context_lines,
                        whole_file: diff_whole_file,
                        ignore_whitespace,
                    });
                }
                if file_encoding_changed
                    && let Some((path, _, _)) = selected_file.as_ref()
                {
                    actions.push(Action::SetFileEncoding {
                        path: path.clone(),
                        encoding: selected_encoding,
                    });
                }
                let selected_submodule = selected_file
                    .as_ref()
                    .filter(|(path, _, _)| {
                        self.statuses
                            .iter()
                            .any(|status| status.path == *path && status.is_submodule)
                    })
                    .map(|(path, _, _)| path.clone());
                let has_file_encoding_override = selected_file.as_ref().is_some_and(|(path, _, _)| {
                    self.file_encoding_overrides.contains_key(path)
                });
                let selected_conflict = selected_file
                    .as_ref()
                    .filter(|(_, staged, _)| !*staged)
                    .filter(|(path, _, _)| {
                        self.statuses
                            .iter()
                            .any(|status| status.path == *path && status.is_unmerged())
                    })
                    .map(|(path, _, _)| path.clone());
                if let Some(path) = selected_conflict.as_ref() {
                    ui.horizontal_wrapped(|ui| {
                        ui.colored_label(egui::Color32::from_rgb(180, 35, 25), "Merge conflict:");
                        ui.add_enabled_ui(!busy, |ui| {
                            if ui.button("Use Ours (current branch)").clicked() {
                                actions.push(Action::AskResolveConflict {
                                    path: path.clone(),
                                    side: ConflictSide::Ours,
                                });
                            }
                            if ui.button("Use Theirs (merged branch)").clicked() {
                                actions.push(Action::AskResolveConflict {
                                    path: path.clone(),
                                    side: ConflictSide::Theirs,
                                });
                            }
                            if ui.button("Mark Resolved").clicked() {
                                actions.push(Action::Stage(path.clone()));
                            }
                            if ui.add_enabled(selected_submodule.is_none(), egui::Button::new("Open Merge Tool...")).clicked() {
                                actions.push(Action::AskRunMergeTool(path.clone()));
                            }
                            if ui.add_enabled(selected_submodule.is_none(), egui::Button::new("Show Base Version")).clicked() {
                                actions.push(Action::ShowConflictBase(path.clone()));
                            }
                        });
                        ui.label(if selected_submodule.is_some() {
                            "Ours/Theirs records that commit without moving the nested checkout. Mark Resolved stages its current HEAD."
                        } else {
                            "Or edit the file, then Mark Resolved."
                        });
                    });
                }
                if let Some(path) = selected_submodule.as_ref() {
                    ui.horizontal_wrapped(|ui| {
                        ui.label("Submodule: stage or unstage as a whole.");
                        if ui
                            .add_enabled(!busy, egui::Button::new("Open Submodule"))
                            .clicked()
                        {
                            open_submodule = Some(path.clone());
                        }
                    });
                }
                let partial_actions_enabled =
                    selected_conflict.is_none()
                        && selected_submodule.is_none()
                        && !self.diff_uses_textconv
                        && self.diff_legacy_encoding.is_none()
                        && !has_file_encoding_override;
                ui.horizontal_wrapped(|ui| {
                    if let Some((path, staged, _)) = selected_file.as_ref() {
                        ui.label(if hunk_count == 0 {
                            "No text hunks".to_owned()
                        } else {
                            format!("Hunk {} of {hunk_count}", self.selected_hunk + 1)
                        });
                        if ui
                            .add_enabled(self.selected_hunk > 0, egui::Button::new("Previous"))
                            .clicked()
                        {
                            self.selected_hunk -= 1;
                            if let Some(change) =
                                first_change_in_hunk(&all_rows, self.selected_hunk)
                            {
                                self.selected_change = change;
                            }
                        }
                        if ui
                            .add_enabled(
                                self.selected_hunk + 1 < hunk_count,
                                egui::Button::new("Next"),
                            )
                            .clicked()
                        {
                            self.selected_hunk += 1;
                            if let Some(change) =
                                first_change_in_hunk(&all_rows, self.selected_hunk)
                            {
                                self.selected_change = change;
                            }
                            self.scroll_to_selected_change = true;
                        }
                        if ui
                            .add_enabled(
                                !busy && hunk_count > 0 && partial_actions_enabled,
                                egui::Button::new(if *staged {
                                    "Unstage Hunk"
                                } else {
                                    "Stage Hunk"
                                }),
                            )
                            .clicked()
                        {
                            actions.push(Action::ApplyHunk {
                                path: path.clone(),
                                hunk_index: self.selected_hunk,
                                unstage: *staged,
                            });
                        }
                        if ui.add_enabled(
                            !busy && hunk_count > 0 && !*staged && partial_actions_enabled,
                            egui::Button::new("Revert Hunk"),
                        ).clicked() {
                            actions.push(Action::AskRevertHunk { path: path.clone(), hunk_index: self.selected_hunk });
                        }
                        if selected_conflict.is_some() {
                            ui.label("Resolve the conflict before staging hunks or lines.");
                        } else if self.diff_uses_textconv {
                            ui.label("Text-converted preview: stage or unstage the whole file.");
                        } else if let Some(encoding) = self.diff_legacy_encoding {
                            ui.label(format!("{encoding} preview: stage or unstage the whole file."));
                        } else if has_file_encoding_override {
                            ui.label("Encoding override: partial edits remain disabled.");
                        }
                    } else if let Some(Selection::Commit(hash)) = &self.selection {
                        ui.label(format!("Commit: {hash}"));
                    } else {
                        ui.label("Select a file to view changes.");
                    }
                });
                ui.horizontal_wrapped(|ui| {
                    if let Some((path, staged, _)) = selected_file.as_ref() {
                        if let Some(line) = changed_lines.get(self.selected_change) {
                            let change_hunk = hunk_for_change(&all_rows, self.selected_change);
                            let summary = format!(
                                "Change {} of {} (hunk {} of {}): {}",
                                self.selected_change + 1,
                                change_count,
                                change_hunk + 1,
                                hunk_count,
                                line.trim_end()
                            );
                            ui.add_sized(
                                [ui.available_width().min(300.0), 20.0],
                                egui::Label::new(egui::RichText::new(&summary).monospace())
                                    .truncate(),
                            )
                            .on_hover_text(summary);
                        } else {
                            ui.label("No changed lines");
                        }
                        if ui
                            .add_enabled(
                                !busy && change_count > 0 && partial_actions_enabled,
                                egui::Button::new(if self.selected_changes(change_count).count() > 1 {
                                    if *staged {
                                        "Unstage Lines"
                                    } else {
                                        "Stage Lines"
                                    }
                                } else if *staged {
                                    "Unstage Line"
                                } else {
                                    "Stage Line"
                                }),
                            )
                            .clicked()
                        {
                            let changes: Vec<_> = self
                                .selected_changes(change_count)
                                .filter_map(|index| {
                                    changed_lines
                                        .get(index)
                                        .map(|line| (index, (*line).to_owned()))
                                })
                                .collect();
                            if changes.len() == 1 {
                                let (change_index, expected_line) = changes[0].clone();
                                actions.push(Action::ApplyLine {
                                    path: path.clone(),
                                    change_index,
                                    expected_line,
                                    unstage: *staged,
                                });
                            } else if !changes.is_empty() {
                                actions.push(Action::ApplyLines {
                                    path: path.clone(),
                                    changes,
                                    unstage: *staged,
                                });
                            }
                        }
                        if ui
                            .add_enabled(
                                !busy && change_count > 0 && !*staged && partial_actions_enabled,
                                egui::Button::new(
                                    if self.selected_changes(change_count).count() > 1 {
                                        "Revert Lines"
                                    } else {
                                        "Revert Line"
                                    },
                                ),
                            )
                            .clicked()
                        {
                            let changes: Vec<_> = self
                                .selected_changes(change_count)
                                .filter_map(|index| {
                                    changed_lines
                                        .get(index)
                                        .map(|line| (index, (*line).to_owned()))
                                })
                                .collect();
                            if changes.len() == 1 {
                                let (change_index, expected_line) = changes[0].clone();
                                actions.push(Action::AskRevertLine {
                                    path: path.clone(),
                                    change_index,
                                    expected_line,
                                });
                            } else if !changes.is_empty() {
                                actions.push(Action::AskRevertLines {
                                    path: path.clone(),
                                    changes,
                                });
                            }
                        }
                    }
                    if let Some(undo) = self.last_revert.as_ref() {
                        if ui.add_enabled(!busy, egui::Button::new("Undo Last Revert"))
                            .on_hover_text(undo.path().display().to_string()).clicked() {
                            actions.push(Action::UndoLastRevert);
                        }
                    }
                });
                let hunk_rows;
                let diff_rows: &[DiffDisplayLine<'_>] = if selected_file.is_some()
                    && hunk_count > 0
                    && !self.diff_whole_file
                {
                    hunk_rows = selected_hunk_rows(&all_rows, self.selected_hunk);
                    &hunk_rows
                } else {
                    &all_rows
                };
                let next_change = ui.input(|input| {
                    !input.modifiers.shift && input.key_pressed(egui::Key::F3)
                });
                let previous_change = ui.input(|input| {
                    input.modifiers.shift && input.key_pressed(egui::Key::F3)
                });
                if previous_change && self.selected_change > 0 {
                    self.selected_change -= 1;
                    self.selected_hunk = hunk_for_change(&all_rows, self.selected_change);
                    self.scroll_to_selected_change = true;
                } else if next_change && self.selected_change + 1 < change_count {
                    self.selected_change += 1;
                    self.selected_hunk = hunk_for_change(&all_rows, self.selected_change);
                    self.scroll_to_selected_change = true;
                }
                let focus_search =
                    ui.input(|input| input.modifiers.ctrl && input.key_pressed(egui::Key::F));
                let close_search = ui.input(|input| input.key_pressed(egui::Key::Escape));
                if focus_search {
                    self.search_open = true;
                }
                if self.search_open && close_search {
                    self.search_open = false;
                }
                let next_search = ui.input(|input| input.key_pressed(egui::Key::F7));
                let previous_search =
                    ui.input(|input| input.modifiers.shift && input.key_pressed(egui::Key::F7));
                self.search
                    .update(diff_rows, self.diff_revision, self.selected_hunk);
                if previous_search {
                    self.search.previous();
                } else if next_search {
                    self.search.next();
                }
                if self.search_open {
                    egui::Panel::bottom(("diff-search-bar", self.repository.root()))
                        .resizable(false)
                        .frame(
                            egui::Frame::new()
                                .fill(ui.visuals().panel_fill)
                                .inner_margin(egui::Margin::symmetric(4, 3)),
                        )
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if ui
                                            .add_enabled(
                                                !self.search.match_rows.is_empty(),
                                                egui::Button::new("Next Match"),
                                            )
                                            .clicked()
                                        {
                                            self.search.next();
                                        }
                                        if ui
                                            .add_enabled(
                                                !self.search.match_rows.is_empty(),
                                                egui::Button::new("Previous Match"),
                                            )
                                            .clicked()
                                        {
                                            self.search.previous();
                                        }
                                        let status = if self.search.query.is_empty() {
                                            "Case-insensitive".to_owned()
                                        } else if self.search.match_rows.is_empty() {
                                            "No matches".to_owned()
                                        } else {
                                            format!(
                                                "{} of {}",
                                                self.search.selected_match + 1,
                                                self.search.match_rows.len()
                                            )
                                        };
                                        ui.add_sized(
                                            [
                                                100.0_f32.min(ui.available_width() * 0.35),
                                                ui.spacing().interact_size.y,
                                            ],
                                            egui::Label::new(&status).truncate(),
                                        )
                                        .on_hover_text(status);
                                        ui.with_layout(
                                            egui::Layout::left_to_right(egui::Align::Center),
                                            |ui| {
                                                ui.label("Find");
                                                let response = ui.add(
                                                    egui::TextEdit::singleline(
                                                        &mut self.search.query,
                                                    )
                                                    .desired_width(ui.available_width())
                                                    .background_color(egui::Color32::from_rgb(
                                                        144, 238, 144,
                                                    ))
                                                    .hint_text("Search diff"),
                                                );
                                                if focus_search {
                                                    response.request_focus();
                                                }
                                            },
                                        );
                                    },
                                );
                            });
                        });
                }
                let row_pitch = DIFF_ROW_HEIGHT;
                let scroll_row = if std::mem::take(&mut self.scroll_to_selected_change) {
                    diff_rows
                        .iter()
                        .position(|row| row.change_index == Some(self.selected_change))
                } else if std::mem::take(&mut self.search.scroll_pending) {
                    self.search.active_row()
                } else {
                    None
                };
                let mut diff_scroll = egui::ScrollArea::both().id_salt("diff-view");
                diff_scroll = diff_scroll.scroll_bar_visibility(
                    egui::containers::scroll_area::ScrollBarVisibility::AlwaysVisible,
                );
                if let Some(row) = scroll_row {
                    diff_scroll = diff_scroll.vertical_scroll_offset(diff_scroll_offset(
                        row,
                        row_pitch,
                        ui.available_height(),
                    ));
                }
                let map_markers = diff_map_markers(&all_rows);
                let body_rect = ui.available_rect_before_wrap();
                let map_rect = (!map_markers.is_empty()).then(|| {
                    egui::Rect::from_min_max(
                        egui::pos2(
                            (body_rect.right() - 12.0).max(body_rect.left()),
                            body_rect.top(),
                        ),
                        body_rect.right_bottom(),
                    )
                });
                let mut diff_rect = body_rect;
                if let Some(map_rect) = map_rect {
                    diff_rect.max.x = map_rect.left();
                }
                let gutter_rect = egui::Rect::from_min_max(
                    diff_rect.left_top(),
                    egui::pos2(
                        (diff_rect.left() + 96.0).min(diff_rect.right()),
                        diff_rect.bottom(),
                    ),
                );
                let gutter_painter = ui.painter_at(gutter_rect);
                gutter_painter.rect_filled(
                    gutter_rect,
                    0.0,
                    egui::Color32::from_rgb(240, 240, 240),
                );
                ui.scope_builder(egui::UiBuilder::new().max_rect(diff_rect), |ui| {
                    ui.set_clip_rect(ui.clip_rect().intersect(diff_rect));
                    ui.spacing_mut().item_spacing.y = 0.0;
                    ui.spacing_mut().interact_size.y = DIFF_ROW_HEIGHT;
                    let content_style = ui.style().clone();
                    configure_scrollbar_style(ui);
                    diff_scroll = diff_scroll.auto_shrink([false, false]);
                    diff_scroll.show_rows(
                        ui,
                        DIFF_ROW_HEIGHT,
                        diff_rows.len(),
                        |ui, visible_rows| {
                            ui.set_style(content_style);
                            let number_clip = egui::Rect::from_min_max(
                                egui::pos2(gutter_rect.left(), ui.clip_rect().top()),
                                egui::pos2(gutter_rect.right(), ui.clip_rect().bottom()),
                            )
                            .intersect(gutter_rect);
                            let number_painter = gutter_painter.with_clip_rect(number_clip);
                            // The scroll area inherits the surrounding horizontal layout; rows must stack.
                            ui.vertical(|ui| {
                                for row_index in visible_rows {
                                    let row = &diff_rows[row_index];
                                    let foreground = match row.kind {
                                        DiffLineKind::Metadata
                                        | DiffLineKind::Hunk
                                        | DiffLineKind::Context => egui::Color32::BLACK,
                                        DiffLineKind::Addition => {
                                            egui::Color32::from_rgb(0, 160, 0)
                                        }
                                        DiffLineKind::Deletion => egui::Color32::RED,
                                    };
                                    let background = if self.search.active_row() == Some(row_index)
                                    {
                                        egui::Color32::from_rgb(255, 215, 100)
                                    } else if self
                                        .search
                                        .match_rows
                                        .binary_search(&row_index)
                                        .is_ok()
                                    {
                                        egui::Color32::from_rgb(255, 245, 180)
                                    } else if row
                                        .change_index
                                        .is_some_and(|change| {
                                            self.selected_changes(change_count).contains(&change)
                                        })
                                    {
                                        egui::Color32::from_rgb(255, 238, 175)
                                    } else {
                                        egui::Color32::TRANSPARENT
                                    };
                                    ui.horizontal(|ui| {
                                        let old_line = row
                                            .old_line
                                            .map(|line| format!("{line:>5}"))
                                            .unwrap_or_else(|| "     ".to_owned());
                                        let new_line = row
                                            .new_line
                                            .map(|line| format!("{line:>5}"))
                                            .unwrap_or_else(|| "     ".to_owned());
                                        let (number_rect, _) = ui.allocate_exact_size(
                                            egui::vec2(96.0, DIFF_ROW_HEIGHT),
                                            egui::Sense::hover(),
                                        );
                                        let font =
                                            egui::TextStyle::Monospace.resolve(ui.style());
                                        let number_color = egui::Color32::from_rgb(136, 136, 136);
                                        for (column, line) in
                                            [old_line, new_line].iter().enumerate()
                                        {
                                            number_painter.text(
                                                egui::pos2(
                                                    gutter_rect.left() + (column + 1) as f32 * 48.0
                                                        - 4.0,
                                                    number_rect.center().y,
                                                ),
                                                egui::Align2::RIGHT_CENTER,
                                                line,
                                                font.clone(),
                                                number_color,
                                            );
                                        }
                                        let displayed_text =
                                            expand_tabs(row.text, self.tab_size);
                                        let mut text = egui::RichText::new(displayed_text)
                                            .font(font)
                                            .color(foreground);
                                        if row.kind == DiffLineKind::Hunk {
                                            text = text.strong();
                                        }
                                        let row_response = ui
                                            .scope(|ui| {
                                                let mut clip = ui.clip_rect();
                                                clip.min.x = clip.min.x.max(gutter_rect.right());
                                                ui.set_clip_rect(clip);
                                                ui.add(
                                                    egui::Label::new(
                                                        text.background_color(background),
                                                    )
                                                    .extend()
                                                    .sense(egui::Sense::click()),
                                                )
                                            })
                                            .inner;
                                        if row_response.clicked()
                                            || row_response
                                                .clicked_by(egui::PointerButton::Secondary)
                                        {
                                            if let Some(change_index) = row.change_index {
                                                pending_change_selection = Some((
                                                    change_index,
                                                    row.hunk_index.unwrap_or(self.selected_hunk),
                                                    ui.input(|input| input.modifiers.shift),
                                                ));
                                            } else if let Some(hunk_index) = row.hunk_index {
                                                if let Some(change_index) =
                                                    first_change_in_hunk(&all_rows, hunk_index)
                                                {
                                                    pending_change_selection =
                                                        Some((change_index, hunk_index, false));
                                                }
                                            }
                                        }
                                        if let Some((path, staged, _)) = selected_file.as_ref() {
                                            let row_hunk =
                                                row.hunk_index.unwrap_or(self.selected_hunk);
                                            let row_change = row
                                                .change_index
                                                .or_else(|| {
                                                    first_change_in_hunk(&all_rows, row_hunk)
                                                })
                                                .unwrap_or(self.selected_change);
                                            row_response.context_menu(|ui| {
                                                let can_apply_hunk = !busy
                                                    && hunk_count > 0
                                                    && partial_actions_enabled;
                                                let can_apply_line = !busy
                                                    && change_count > 0
                                                    && partial_actions_enabled
                                                    && changed_lines.get(row_change).is_some();
                                                if ui
                                                    .add_enabled(
                                                        can_apply_hunk,
                                                        egui::Button::new(if *staged {
                                                            "Unstage Hunk From Commit"
                                                        } else {
                                                            "Stage Hunk For Commit"
                                                        }),
                                                    )
                                                    .clicked()
                                                {
                                                    actions.push(Action::ApplyHunk {
                                                        path: path.clone(),
                                                        hunk_index: row_hunk,
                                                        unstage: *staged,
                                                    });
                                                    ui.close();
                                                }
                                                if ui
                                                    .add_enabled(
                                                        can_apply_line,
                                                        egui::Button::new(if *staged {
                                                            "Unstage Line From Commit"
                                                        } else {
                                                            "Stage Line For Commit"
                                                        }),
                                                    )
                                                    .clicked()
                                                {
                                                    if let Some(line) = changed_lines.get(row_change)
                                                    {
                                                        actions.push(Action::ApplyLine {
                                                            path: path.clone(),
                                                            change_index: row_change,
                                                            expected_line: (*line).to_owned(),
                                                            unstage: *staged,
                                                        });
                                                    }
                                                    ui.close();
                                                }
                                                ui.separator();
                                                if ui
                                                    .add_enabled(
                                                        can_apply_hunk && !*staged,
                                                        egui::Button::new("Revert Hunk"),
                                                    )
                                                    .clicked()
                                                {
                                                    actions.push(Action::AskRevertHunk {
                                                        path: path.clone(),
                                                        hunk_index: row_hunk,
                                                    });
                                                    ui.close();
                                                }
                                                if ui
                                                    .add_enabled(
                                                        can_apply_line && !*staged,
                                                        egui::Button::new("Revert Line"),
                                                    )
                                                    .clicked()
                                                {
                                                    if let Some(line) = changed_lines.get(row_change)
                                                    {
                                                        actions.push(Action::AskRevertLine {
                                                            path: path.clone(),
                                                            change_index: row_change,
                                                            expected_line: (*line).to_owned(),
                                                        });
                                                    }
                                                    ui.close();
                                                }
                                                if ui
                                                    .add_enabled(
                                                        !busy && self.last_revert.is_some(),
                                                        egui::Button::new("Undo Last Revert"),
                                                    )
                                                    .clicked()
                                                {
                                                    actions.push(Action::UndoLastRevert);
                                                    ui.close();
                                                }
                                                ui.separator();
                                                if ui
                                                    .add_enabled(
                                                        self.diff_context_lines > 0,
                                                        egui::Button::new("Show Less Context"),
                                                    )
                                                    .clicked()
                                                {
                                                    actions.push(Action::SetDiffOptions {
                                                        context_lines: self
                                                            .diff_context_lines
                                                            .saturating_sub(1),
                                                        whole_file: self.diff_whole_file,
                                                        ignore_whitespace: self.ignore_whitespace,
                                                    });
                                                    ui.close();
                                                }
                                                if ui
                                                    .add_enabled(
                                                        self.diff_context_lines < 99,
                                                        egui::Button::new("Show More Context"),
                                                    )
                                                    .clicked()
                                                {
                                                    actions.push(Action::SetDiffOptions {
                                                        context_lines: (self.diff_context_lines
                                                            + 1)
                                                            .min(99),
                                                        whole_file: self.diff_whole_file,
                                                        ignore_whitespace: self.ignore_whitespace,
                                                    });
                                                    ui.close();
                                                }
                                                let mut whole_file = self.diff_whole_file;
                                                if ui
                                                    .checkbox(
                                                        &mut whole_file,
                                                        "Always Show Entire File",
                                                    )
                                                    .changed()
                                                {
                                                    actions.push(Action::SetDiffOptions {
                                                        context_lines: self.diff_context_lines,
                                                        whole_file,
                                                        ignore_whitespace: self.ignore_whitespace,
                                                    });
                                                    ui.close();
                                                }
                                                ui.separator();
                                                if ui
                                                    .add_enabled(
                                                        self.selected_change + 1 < change_count,
                                                        egui::Button::new("Next Change"),
                                                    )
                                                    .clicked()
                                                {
                                                    self.selected_change += 1;
                                                    self.selected_hunk = hunk_for_change(
                                                        &all_rows,
                                                        self.selected_change,
                                                    );
                                                    self.scroll_to_selected_change = true;
                                                    ui.close();
                                                }
                                                if ui
                                                    .add_enabled(
                                                        self.selected_change > 0,
                                                        egui::Button::new("Previous Change"),
                                                    )
                                                    .clicked()
                                                {
                                                    self.selected_change -= 1;
                                                    self.selected_hunk = hunk_for_change(
                                                        &all_rows,
                                                        self.selected_change,
                                                    );
                                                    self.scroll_to_selected_change = true;
                                                    ui.close();
                                                }
                                                if ui.button("Find Text...").clicked() {
                                                    self.search_open = true;
                                                    ui.close();
                                                }
                                                if ui.button("Copy All").clicked() {
                                                    ui.ctx().copy_text(self.diff.clone());
                                                    ui.close();
                                                }
                                            });
                                        }
                                    });
                                }
                            });
                        },
                    );
                });
                if let Some(map_rect) = map_rect {
                    ui.scope_builder(egui::UiBuilder::new().max_rect(map_rect), |ui| {
                        if let Some(marker) = draw_diff_change_map(
                            ui,
                            &map_markers,
                            hunk_for_change(&all_rows, self.selected_change),
                            self.selected_change,
                            map_rect.height(),
                        ) {
                            self.selected_hunk = marker.hunk_index;
                            self.selected_change = marker.change_index;
                            self.search.scroll_pending = false;
                            self.scroll_to_selected_change = true;
                        }
                    });
                }
            });

        if let Some((change, hunk_index, extend)) = pending_change_selection {
            self.select_change(change, hunk_index, extend);
        }
        for action in actions {
            self.execute(action);
        }
        self.poll_branches(ui.ctx());
        self.poll_commits(ui.ctx());
        self.poll_selected_diff(ui.ctx());
        let mut story_override_changed = false;
        if let Some(story_override) = story_override_change {
            self.set_story_override(story_override);
            story_override_changed = true;
        }
        if let Some(error) = story_assignment_error {
            self.status_message = error;
        }
        if open_add_tool {
            self.tool_dialog = Some(ToolDialog::Add(GuiToolDraft {
                confirm: true,
                ask_args: true,
                arg_prompt: "Arguments".to_owned(),
                ..GuiToolDraft::default()
            }));
        }
        if open_remove_tool {
            match self.repository.gui_tool_config_scopes() {
                Ok(scopes) => {
                    self.tool_dialog = Some(ToolDialog::Remove {
                        scopes,
                        selected: None,
                    });
                }
                Err(error) => {
                    self.status_message = format!("Could not list configured tools: {error}");
                }
            }
        }
        if request_story_details {
            self.show_story_details = true;
            if matches!(self.story_details, StoryDetailsState::Idle) {
                self.request_story_details(ui.ctx().clone());
            }
        }
        if request_worktrees {
            self.request_worktrees(ui.ctx().clone());
        }
        self.poll_story_details(ui.ctx());
        self.show_story_details_window(ui.ctx());
        self.show_tool_dialog(ui.ctx());
        self.show_remote_dialog(ui.ctx());
        self.show_tag_dialog(ui.ctx());
        self.show_file_browser(ui.ctx());
        self.show_blame_commit_preview(ui.ctx());
        self.show_blame_history_preview(ui.ctx());
        self.show_conflict_base_preview(ui.ctx());
        self.show_confirmation(ui.ctx());
        self.show_tool_output_window(ui.ctx());
        self.show_spelling_window(ui.ctx());
        RepoTabUiResult {
            open_worktree,
            open_submodule,
            story_override_changed,
            worktrees_expanded_changed,
        }
    }

    fn show_file_browser(&mut self, context: &egui::Context) {
        let busy = self.operation_running();
        let Some(browser) = &mut self.file_browser else {
            return;
        };
        let mut open = true;
        let mut action = None;
        egui::Window::new("Files")
            .open(&mut open)
            .default_size([1200.0, 850.0])
            .min_size([1000.0, 700.0])
            .show(context, |ui| {
                ui.add_enabled_ui(!busy, |ui| {
                    ui.horizontal(|ui| {
                        if ui
                            .selectable_label(
                                browser.source == FileBrowserSource::Committed,
                                "Committed Snapshot",
                            )
                            .clicked()
                            && browser.source != FileBrowserSource::Committed
                        {
                            browser.source = FileBrowserSource::Committed;
                            browser.files = None;
                            browser.working_files = None;
                            browser.preview = None;
                            action = Some(Action::LoadTree(browser.revision.clone()));
                        }
                        if ui
                            .selectable_label(
                                browser.source == FileBrowserSource::WorkingTree,
                                "Working Tree",
                            )
                            .clicked()
                            && browser.source != FileBrowserSource::WorkingTree
                        {
                            browser.source = FileBrowserSource::WorkingTree;
                            browser.files = None;
                            browser.working_files = None;
                            browser.preview = None;
                            action = Some(Action::LoadWorkingTree);
                        }
                    });
                    match browser.source {
                        FileBrowserSource::Committed => {
                            ui.label("Read-only committed snapshot. Submodules are not expanded.");
                            ui.horizontal(|ui| {
                                ui.label("Revision");
                                if ui.text_edit_singleline(&mut browser.revision).changed() {
                                    browser.files = None;
                                    browser.preview = None;
                                    browser.blame_history.clear();
                                    browser.blame_scroll_to = None;
                                }
                                if ui
                                    .add_enabled(
                                        !browser.revision.trim().is_empty(),
                                        egui::Button::new("Load"),
                                    )
                                    .clicked()
                                {
                                    browser.revision = browser.revision.trim().to_owned();
                                    action = Some(Action::LoadTree(browser.revision.clone()));
                                }
                            });
                        }
                        FileBrowserSource::WorkingTree => {
                            ui.label(
                                "Read-only regular files tracked by Git or unignored and untracked.",
                            );
                            if ui.button("Reload").clicked() {
                                action = Some(Action::LoadWorkingTree);
                            }
                        }
                    }
                    ui.horizontal(|ui| {
                        ui.label("Filter path");
                        ui.text_edit_singleline(&mut browser.filter);
                    });
                    match browser.source {
                        FileBrowserSource::Committed => {
                            if let Some(files) = &browser.files {
                                ui.label(format!("{} committed files", files.len()));
                                let filter = browser.filter.to_lowercase();
                                let filtered: Vec<_> = files
                                    .iter()
                                    .filter(|file| {
                                        file.path
                                            .to_string_lossy()
                                            .to_lowercase()
                                            .contains(&filter)
                                    })
                                    .collect();
                                let row_height = ui.text_style_height(&egui::TextStyle::Body);
                                egui::ScrollArea::vertical()
                                    .id_salt("committed-file-list")
                                    .max_height(300.0)
                                    .show_rows(ui, row_height, filtered.len(), |ui, rows| {
                                        for file in &filtered[rows] {
                                            let selected = browser
                                                .preview
                                                .as_ref()
                                                .is_some_and(|(path, _)| path == &file.path);
                                            if ui
                                                .selectable_label(
                                                    selected,
                                                    file.path.to_string_lossy(),
                                                )
                                                .clicked()
                                            {
                                                action = Some(Action::PreviewBlob {
                                                    revision: browser.revision.clone(),
                                                    file: (*file).clone(),
                                                });
                                            }
                                        }
                                    });
                            }
                        }
                        FileBrowserSource::WorkingTree => {
                            if let Some(files) = &browser.working_files {
                                ui.label(format!("{} working-tree files", files.len()));
                                let filter = browser.filter.to_lowercase();
                                let filtered: Vec<_> = files
                                    .iter()
                                    .filter(|path| {
                                        path.to_string_lossy()
                                            .to_lowercase()
                                            .contains(&filter)
                                    })
                                    .collect();
                                let row_height = ui.text_style_height(&egui::TextStyle::Body);
                                egui::ScrollArea::vertical()
                                    .id_salt("working-tree-file-list")
                                    .max_height(300.0)
                                    .show_rows(ui, row_height, filtered.len(), |ui, rows| {
                                        for path in &filtered[rows] {
                                            let selected = browser
                                                .preview
                                                .as_ref()
                                                .is_some_and(|(selected, _)| selected == *path);
                                            if ui
                                                .selectable_label(
                                                    selected,
                                                    path.to_string_lossy(),
                                                )
                                                .clicked()
                                            {
                                                action = Some(Action::PreviewWorkingFile(
                                                    (*path).clone(),
                                                ));
                                            }
                                        }
                                    });
                                    }
                        }
                    }
                });
                if busy {
                    ui.spinner();
                }
                if ui
                    .add_enabled(
                        !busy && !browser.blame_history.is_empty(),
                        egui::Button::new("Back to Previous Blame"),
                    )
                    .clicked()
                {
                    action = Some(Action::BlameBack);
                }
                if let Some((path, preview)) = &mut browser.preview {
                    ui.separator();
                    match browser.source {
                        FileBrowserSource::Committed => {
                            ui.label(format!("{} at {}", path.display(), browser.revision));
                            if let Some(file) = browser
                                .files
                                .as_ref()
                                .and_then(|files| files.iter().find(|file| file.path == *path))
                            {
                                ui.label(format!("Snapshot commit: {}", file.commit_id));
                                ui.horizontal(|ui| {
                                    if ui
                                        .add_enabled(!busy, egui::Button::new("Blame"))
                                        .clicked()
                                    {
                                        action = Some(Action::BlameFile {
                                            revision: browser.revision.clone(),
                                            file: file.clone(),
                                        });
                                    }
                                    if ui
                                        .add_enabled(!busy, egui::Button::new("Show Contents"))
                                        .clicked()
                                    {
                                        action = Some(Action::PreviewBlob {
                                            revision: browser.revision.clone(),
                                            file: file.clone(),
                                        });
                                    }
                                });
                            }
                        }
                        FileBrowserSource::WorkingTree => {
                            ui.label(format!("{} in working tree", path.display()));
                        }
                    }
                    match preview {
                        FilePreview::Contents(text) => {
                            egui::ScrollArea::both()
                                .id_salt("file-browser-preview")
                                .show(ui, |ui| {
                                    ui.add(egui::TextEdit::multiline(text)
                                        .code_editor()
                                        .desired_width(f32::INFINITY)
                                        .interactive(false));
                                });
                        }
                        FilePreview::Blame(lines) => {
                            ui.label("Click a commit for its message and patch; right-click it for Blame Parent Commit. Added lines jump to the nearest parent line.");
                            if lines.is_empty() {
                                ui.label("This file is empty at the selected commit.");
                            }
                            egui::ScrollArea::both()
                                .id_salt("file-browser-blame")
                                .show(ui, |ui| {
                                    ui.set_min_width(1140.0);
                                    let row_height = ui.text_style_height(&egui::TextStyle::Body);
                                    ui.horizontal(|ui| {
                                        ui.add_sized([55.0, row_height], egui::Label::new(egui::RichText::new("Line").strong()));
                                        ui.add_sized([105.0, row_height], egui::Label::new(egui::RichText::new("Commit").strong()));
                                        ui.add_sized([70.0, row_height], egui::Label::new(egui::RichText::new("History").strong()));
                                        ui.add_sized([145.0, row_height], egui::Label::new(egui::RichText::new("Author").strong()));
                                        ui.add_sized([235.0, row_height], egui::Label::new(egui::RichText::new("Summary").strong()));
                                        ui.add_sized([530.0, row_height], egui::Label::new(egui::RichText::new("Content").strong()));
                                    });
                                    let mut rows_area = egui::ScrollArea::vertical()
                                        .id_salt("committed-file-blame-rows");
                                    if let Some(line) = browser.blame_scroll_to.take() {
                                        rows_area = rows_area.vertical_scroll_offset(
                                            line.saturating_sub(1) as f32 * (row_height + ui.spacing().item_spacing.y),
                                        );
                                    }
                                    rows_area
                                        .show_rows(ui, row_height, lines.len(), |ui, rows| {
                                            for line in &lines[rows] {
                                                ui.horizontal(|ui| {
                                                    ui.add_sized(
                                                        [55.0, row_height],
                                                        egui::Label::new(line.line_number.to_string()).truncate(),
                                                    );
                                                    let commit = ui.add_enabled_ui(!busy, |ui| ui.add_sized(
                                                        [105.0, row_height],
                                                        egui::Button::new(&line.commit_id[..12]).frame(false),
                                                    )).inner
                                                    .on_hover_text(format!("Show commit {}. Right-click for parent blame.", line.commit_id));
                                                    if commit.clicked() {
                                                        action = Some(Action::ShowBlameCommit(line.commit_id.clone()));
                                                    }
                                                    commit.context_menu(|ui| {
                                                        if ui.button("Show Nearby Commits").clicked() {
                                                            action = Some(Action::ShowBlameHistory(
                                                                line.commit_id.clone(),
                                                            ));
                                                            ui.close();
                                                        }
                                                        if ui.button("Open History in gitk").clicked() {
                                                            action = Some(Action::OpenBlameHistory(
                                                                line.commit_id.clone(),
                                                            ));
                                                            ui.close();
                                                        }
                                                        if ui.add_enabled(
                                                            !busy && line.previous.is_some(),
                                                            egui::Button::new("Blame Parent Commit"),
                                                        )
                                                        .on_disabled_hover_text("This file has no earlier version for this line.")
                                                        .clicked() {
                                                            action = Some(Action::BlameParent {
                                                                revision: browser.revision.clone(),
                                                                path: path.clone(),
                                                                line: line.clone(),
                                                            });
                                                            ui.close();
                                                        }
                                                    });
                                                    if ui
                                                        .add_enabled(
                                                            !busy,
                                                            egui::Button::new("History")
                                                                .small()
                                                                .min_size(egui::vec2(70.0, row_height)),
                                                        )
                                                        .on_hover_text("Show nearby commits in app.")
                                                        .clicked()
                                                    {
                                                        action = Some(Action::ShowBlameHistory(
                                                            line.commit_id.clone(),
                                                        ));
                                                    }
                                                    ui.add_sized(
                                                        [145.0, row_height],
                                                        egui::Label::new(&line.author).truncate(),
                                                    )
                                                    .on_hover_text(&line.author);
                                                    ui.add_sized(
                                                        [235.0, row_height],
                                                        egui::Label::new(&line.summary).truncate(),
                                                    )
                                                    .on_hover_text(&line.summary);
                                                    ui.add_sized(
                                                        [530.0, row_height],
                                                        egui::Label::new(expand_tabs(
                                                            &line.text,
                                                            self.tab_size,
                                                        ))
                                                        .truncate(),
                                                    )
                                                        .on_hover_text(expand_tabs(
                                                            &line.text,
                                                            self.tab_size,
                                                        ));
                                                });
                                            }
                                        });
                                });
                        }
                    }
                }
            });
        if !open {
            self.file_browser = None;
        }
        if let Some(action) = action {
            self.execute(action);
        }
    }

    fn show_blame_commit_preview(&mut self, context: &egui::Context) {
        let Some((commit_id, patch)) = &mut self.blame_commit_preview else {
            return;
        };
        let mut open = true;
        egui::Window::new("Blamed Commit")
            .open(&mut open)
            .default_size([900.0, 600.0])
            .show(context, |ui| {
                ui.label(format!("{commit_id} — read-only commit message and patch"));
                egui::ScrollArea::both()
                    .id_salt("blame-commit-preview")
                    .show(ui, |ui| {
                        ui.add(
                            egui::TextEdit::multiline(patch)
                                .code_editor()
                                .desired_width(f32::INFINITY)
                                .interactive(false),
                        );
                    });
            });
        if !open {
            self.blame_commit_preview = None;
        }
    }

    fn show_blame_history_preview(&mut self, context: &egui::Context) {
        let Some(preview) = &self.blame_history_preview else {
            return;
        };
        let mut open = true;
        let mut action = None;
        egui::Window::new("Blame History")
            .open(&mut open)
            .default_size([820.0, 520.0])
            .min_width(680.0)
            .min_height(320.0)
            .show(context, |ui| {
                let selected = format!(
                    "Selected {} · radius: {} day{}",
                    &preview.commit_id[..preview.commit_id.len().min(12)],
                    preview.radius,
                    if preview.radius == 1 { "" } else { "s" }
                );
                ui.label(egui::RichText::new(selected).strong());
                ui.label(format!(
                    "{} nearby commit{}; select one to inspect its message and patch.",
                    preview.commits.len(),
                    if preview.commits.len() == 1 { "" } else { "s" }
                ));
                ui.separator();
                let row_height = (ui.text_style_height(&egui::TextStyle::Body) + 6.0).max(22.0);
                egui::Frame::new()
                    .fill(ui.visuals().faint_bg_color)
                    .inner_margin(egui::Margin::symmetric(4, 2))
                    .show(ui, |ui| {
                        ui.set_min_width(700.0);
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 8.0;
                            ui.add_sized(
                                [96.0, row_height],
                                egui::Label::new(egui::RichText::new("Date").strong()),
                            );
                            ui.add_sized(
                                [92.0, row_height],
                                egui::Label::new(egui::RichText::new("Commit").strong()),
                            );
                            ui.add_sized(
                                [170.0, row_height],
                                egui::Label::new(egui::RichText::new("Author").strong()),
                            );
                            ui.add_sized(
                                [ui.available_width(), row_height],
                                egui::Label::new(egui::RichText::new("Subject").strong()),
                            );
                        });
                    });
                egui::ScrollArea::both()
                    .id_salt("blame-history-preview")
                    .min_scrolled_height(72.0)
                    .max_height(360.0)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        if preview.commits.is_empty() {
                            ui.label("No commits were found in the configured date window.");
                        }
                        ui.set_min_width(700.0);
                        ui.spacing_mut().item_spacing.y = 0.0;
                        for (row, commit) in preview.commits.iter().enumerate() {
                            let selected = commit.hash == preview.commit_id;
                            let row_width = ui.available_width().max(700.0);
                            let row_response = ui
                                .allocate_ui_with_layout(
                                    egui::vec2(row_width, row_height),
                                    egui::Layout::left_to_right(egui::Align::Center),
                                    |ui| {
                                        ui.set_min_size(egui::vec2(row_width, row_height));
                                        let row_rect = ui.max_rect();
                                        let response = ui.interact(
                                            row_rect,
                                            ui.scope_id().with(("blame-history-row", &commit.hash)),
                                            egui::Sense::click(),
                                        );
                                        let fill = if selected {
                                            Some(ui.visuals().selection.bg_fill)
                                        } else if response.hovered() {
                                            Some(ui.visuals().widgets.hovered.bg_fill)
                                        } else if row % 2 == 1 {
                                            Some(ui.visuals().faint_bg_color)
                                        } else {
                                            None
                                        };
                                        if let Some(fill) = fill {
                                            ui.painter().rect_filled(row_rect, 0.0, fill);
                                        }
                                        ui.spacing_mut().item_spacing.x = 8.0;
                                        ui.add_space(4.0);
                                        ui.add_sized(
                                            [96.0, row_height],
                                            egui::Label::new(&commit.date).truncate(),
                                        );
                                        ui.add_sized(
                                            [92.0, row_height],
                                            egui::Label::new(
                                                egui::RichText::new(&commit.short_hash).monospace(),
                                            )
                                            .truncate(),
                                        )
                                        .on_hover_text(&commit.hash);
                                        ui.add_sized(
                                            [170.0, row_height],
                                            egui::Label::new(&commit.author).truncate(),
                                        )
                                        .on_hover_text(&commit.author);
                                        ui.add_sized(
                                            [ui.available_width(), row_height],
                                            egui::Label::new(if selected {
                                                egui::RichText::new(&commit.subject).strong()
                                            } else {
                                                egui::RichText::new(&commit.subject)
                                            })
                                            .truncate(),
                                        )
                                        .on_hover_text(&commit.subject);
                                        response
                                    },
                                )
                                .inner
                                .on_hover_text("Show this commit's full message and patch.");
                            if row_response.clicked() {
                                action = Some(Action::ShowBlameCommit(commit.hash.clone()));
                            }
                        }
                    });
                ui.separator();
                ui.horizontal(|ui| {
                    ui.label("Click any row to inspect the commit.");
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button("Open in gitk").clicked() {
                            action = Some(Action::OpenBlameHistory(preview.commit_id.clone()));
                        }
                    });
                });
            });
        if !open {
            self.blame_history_preview = None;
        }
        if let Some(action) = action {
            self.execute(action);
        }
    }

    fn show_conflict_base_preview(&mut self, context: &egui::Context) {
        let Some((path, text)) = &mut self.conflict_base_preview else {
            return;
        };
        let mut open = true;
        egui::Window::new("Conflict Base Version")
            .open(&mut open)
            .default_size([760.0, 480.0])
            .show(context, |ui| {
                ui.label(format!("{} — read-only index stage 1", path.display()));
                ui.add(
                    egui::TextEdit::multiline(text)
                        .code_editor()
                        .desired_width(f32::INFINITY)
                        .interactive(false),
                );
            });
        if !open {
            self.conflict_base_preview = None;
        }
    }

    fn show_tag_dialog(&mut self, context: &egui::Context) {
        let busy = self.operation_running();
        let Some(draft) = &mut self.tag_draft else {
            return;
        };
        let mut open = true;
        let mut action = None;
        egui::Window::new("Tags")
            .open(&mut open)
            .default_width(420.0)
            .show(context, |ui| {
                ui.label("Local tags: creation/deletion here does not change any remote.");
                ui.add_enabled_ui(!busy, |ui| {
                    if self.branches_receiver.is_some() {
                        ui.spinner();
                    }
                    egui::ScrollArea::vertical()
                        .max_height(180.0)
                        .show(ui, |ui| {
                            for tag in &self.tags {
                                ui.selectable_value(&mut draft.selected, tag.clone(), tag);
                            }
                        });
                    if ui
                        .add_enabled(
                            self.tags.contains(&draft.selected),
                            egui::Button::new("Delete Selected Tag..."),
                        )
                        .clicked()
                    {
                        action = Some(Action::AskDeleteTag(draft.selected.clone()));
                    }
                    ui.separator();
                    ui.label("New tag name");
                    ui.text_edit_singleline(&mut draft.name);
                    ui.label("Target commit (branch, tag or commit ID)");
                    ui.text_edit_singleline(&mut draft.target);
                    ui.checkbox(&mut draft.annotated, "Annotated tag");
                    if draft.annotated {
                        ui.checkbox(&mut draft.signed, "Sign tag");
                        ui.label("Annotation");
                        ui.text_edit_multiline(&mut draft.message);
                    } else {
                        draft.signed = false;
                    }
                    if ui
                        .add_enabled(
                            !draft.name.trim().is_empty()
                                && !draft.target.trim().is_empty()
                                && (!draft.annotated || !draft.message.trim().is_empty()),
                            egui::Button::new("Create Tag"),
                        )
                        .clicked()
                    {
                        action = Some(Action::CreateTag {
                            name: draft.name.trim().to_owned(),
                            target: draft.target.trim().to_owned(),
                            message: draft.annotated.then(|| draft.message.clone()),
                            signed: draft.signed,
                        });
                    }
                    ui.separator();
                    ui.label("Remote tags");
                    let previous_remote = draft.remote.clone();
                    egui::ComboBox::from_id_salt("tag-remote-selector")
                        .selected_text(&draft.remote)
                        .show_ui(ui, |ui| {
                            for remote in &self.remotes {
                                ui.selectable_value(&mut draft.remote, remote.clone(), remote);
                            }
                        });
                    if draft.remote != previous_remote {
                        draft.remote_tags = None;
                        draft.selected_remote_tag.clear();
                    }
                    let has_remote = self.remotes.contains(&draft.remote);
                    if ui
                        .add_enabled(
                            has_remote && self.tags.contains(&draft.selected),
                            egui::Button::new("Push Selected Local Tag..."),
                        )
                        .clicked()
                    {
                        action = Some(Action::AskPushTag {
                            remote: draft.remote.clone(),
                            name: draft.selected.clone(),
                        });
                    }
                    if ui
                        .add_enabled(has_remote, egui::Button::new("Load Remote Tags"))
                        .clicked()
                    {
                        action = Some(Action::LoadRemoteTags(draft.remote.clone()));
                    }
                    if let Some(tags) = &draft.remote_tags {
                        if tags.is_empty() {
                            ui.label("No tags on this remote.");
                        }
                        egui::ScrollArea::vertical()
                            .id_salt("remote-tag-list")
                            .max_height(140.0)
                            .show(ui, |ui| {
                                for tag in tags {
                                    ui.selectable_value(
                                        &mut draft.selected_remote_tag,
                                        tag.clone(),
                                        tag,
                                    );
                                }
                            });
                        if ui
                            .add_enabled(
                                has_remote && tags.contains(&draft.selected_remote_tag),
                                egui::Button::new("Delete Selected Remote Tag..."),
                            )
                            .clicked()
                        {
                            action = Some(Action::AskDeleteRemoteTag {
                                remote: draft.remote.clone(),
                                name: draft.selected_remote_tag.clone(),
                            });
                        }
                    }
                    ui.label("Remote changes require confirmation. Push never forces replacement.");
                });
                if let Some(cancellation) = &self.operation_cancellation {
                    if ui
                        .add_enabled(
                            !cancellation.is_cancelled(),
                            egui::Button::new("Cancel Network Operation"),
                        )
                        .clicked()
                    {
                        action = Some(Action::CancelOperation);
                    }
                }
            });
        if !open && !busy {
            self.tag_draft = None;
        }
        if let Some(action) = action {
            self.execute(action);
        }
    }

    fn show_remote_dialog(&mut self, context: &egui::Context) {
        let busy = self.operation_running();
        let Some(draft) = &mut self.remote_draft else {
            return;
        };
        let mut open = true;
        let mut action = None;
        egui::Window::new("Add Remote")
            .open(&mut open)
            .collapsible(false)
            .show(context, |ui| {
                ui.add_enabled_ui(!busy, |ui| {
                    ui.label("Name");
                    ui.text_edit_singleline(&mut draft.name);
                    ui.label("URL or local repository path");
                    ui.text_edit_singleline(&mut draft.url);
                    ui.label("Adds configuration only; use Fetch to download branches.");
                    if ui
                        .add_enabled(
                            !draft.name.trim().is_empty() && !draft.url.trim().is_empty(),
                            egui::Button::new("Add"),
                        )
                        .clicked()
                    {
                        action = Some(Action::AddRemote {
                            name: draft.name.trim().to_owned(),
                            url: draft.url.trim().to_owned(),
                        });
                    }
                });
            });
        if !open && !busy {
            self.remote_draft = None;
        }
        if let Some(action) = action {
            self.execute(action);
        }
    }

    fn show_tool_dialog(&mut self, context: &egui::Context) {
        let busy = self.operation_running();
        let Some(dialog) = &mut self.tool_dialog else {
            return;
        };
        let mut open = true;
        let mut close = false;
        let mut add_tool = None;
        let mut remove_tool = None;
        match dialog {
            ToolDialog::Add(draft) => {
                egui::Window::new("Add Git GUI Tool")
                    .open(&mut open)
                    .collapsible(false)
                    .resizable(true)
                    .default_width(420.0)
                    .show(context, |ui| {
                        ui.label("Use '/' in the name to create nested menus.");
                        ui.label("Name");
                        ui.text_edit_singleline(&mut draft.name);
                        ui.label("Command");
                        ui.text_edit_multiline(&mut draft.command);
                        ui.checkbox(&mut draft.global, "Add globally");
                        ui.checkbox(&mut draft.confirm, "Confirm before running");
                        ui.checkbox(&mut draft.needs_file, "Require a selected file");
                        ui.checkbox(&mut draft.no_console, "Hide command output");
                        ui.checkbox(&mut draft.no_rescan, "Do not rescan after running");
                        ui.checkbox(&mut draft.ask_args, "Ask for additional arguments");
                        if draft.ask_args {
                            ui.horizontal(|ui| {
                                ui.label("Arguments prompt");
                                ui.text_edit_singleline(&mut draft.arg_prompt);
                            });
                        }
                        ui.checkbox(&mut draft.ask_revision, "Ask for a revision");
                        if draft.ask_revision {
                            ui.horizontal(|ui| {
                                ui.label("Revision prompt");
                                ui.text_edit_singleline(&mut draft.rev_prompt);
                            });
                            ui.checkbox(
                                &mut draft.rev_unmerged,
                                "Limit revision choices to unmerged revisions",
                            );
                        }
                        ui.horizontal(|ui| {
                            ui.label("Window title");
                            ui.text_edit_singleline(&mut draft.title);
                        });
                        ui.label("Confirmation prompt (optional)");
                        ui.text_edit_singleline(&mut draft.prompt);
                        ui.horizontal(|ui| {
                            if ui.button("Cancel").clicked() {
                                close = true;
                            }
                            if ui
                                .add_enabled(
                                    !busy
                                        && !draft.name.trim().is_empty()
                                        && !draft.command.trim().is_empty(),
                                    egui::Button::new("Add"),
                                )
                                .clicked()
                            {
                                add_tool = Some((
                                    GuiTool {
                                        name: draft.name.trim().to_owned(),
                                        command: draft.command.clone(),
                                        title: nonempty_option(&draft.title),
                                        prompt: nonempty_option(&draft.prompt),
                                        confirm: draft.confirm,
                                        needs_file: draft.needs_file,
                                        no_console: draft.no_console,
                                        no_rescan: draft.no_rescan,
                                        arg_prompt: draft.ask_args.then(|| {
                                            if draft.arg_prompt.trim().is_empty() {
                                                "Arguments".to_owned()
                                            } else {
                                                draft.arg_prompt.trim().to_owned()
                                            }
                                        }),
                                        rev_prompt: draft.ask_revision.then(|| {
                                            if draft.rev_prompt.trim().is_empty() {
                                                "Revision".to_owned()
                                            } else {
                                                draft.rev_prompt.trim().to_owned()
                                            }
                                        }),
                                        rev_unmerged: draft.rev_unmerged,
                                    },
                                    draft.global,
                                ));
                                close = true;
                            }
                        });
                    });
            }
            ToolDialog::Remove { scopes, selected } => {
                egui::Window::new("Remove Git GUI Tool")
                    .open(&mut open)
                    .collapsible(false)
                    .resizable(false)
                    .show(context, |ui| {
                        ui.label("System-defined tools cannot be removed.");
                        egui::ScrollArea::vertical()
                            .max_height(280.0)
                            .show(ui, |ui| {
                                for scope in scopes.iter() {
                                    let source = match (scope.local, scope.global, scope.system) {
                                        (true, true, true) => "local, global, system",
                                        (true, true, false) => "local, global",
                                        (true, false, true) => "local, system",
                                        (false, true, true) => "global, system",
                                        (true, false, false) => "repository",
                                        (false, true, false) => "global",
                                        (false, false, true) => "system",
                                        _ => "unknown",
                                    };
                                    let label = format!("{}  ({source})", scope.name);
                                    let removable = scope.local || scope.global;
                                    let mut clicked = false;
                                    ui.add_enabled_ui(removable, |ui| {
                                        clicked = ui
                                            .selectable_label(
                                                selected.as_deref() == Some(&scope.name),
                                                label,
                                            )
                                            .clicked();
                                    });
                                    if removable {
                                        if clicked {
                                            *selected = Some(scope.name.clone());
                                        }
                                    }
                                }
                            });
                        ui.horizontal(|ui| {
                            if ui.button("Cancel").clicked() {
                                close = true;
                            }
                            if ui
                                .add_enabled(
                                    !busy
                                        && selected.as_ref().is_some_and(|name| {
                                            scopes.iter().any(|scope| {
                                                scope.name == *name && (scope.local || scope.global)
                                            })
                                        }),
                                    egui::Button::new("Remove"),
                                )
                                .clicked()
                            {
                                remove_tool = selected.clone();
                                close = true;
                            }
                        });
                    });
            }
        }
        if !open || close {
            self.tool_dialog = None;
        }
        if let Some((tool, global)) = add_tool {
            self.start_operation(GitOperation::AddGuiTool { tool, global });
        }
        if let Some(name) = remove_tool {
            self.start_operation(GitOperation::RemoveGuiTool(name));
        }
    }

    fn show_confirmation(&mut self, context: &egui::Context) {
        let Some(mut confirmation) = self.confirmation.clone() else {
            return;
        };
        let prompt = match &confirmation {
            Confirmation::Discard(path) => format!(
                "Discard unstaged changes to '{}'? This cannot be undone.",
                path.display()
            ),
            Confirmation::DiscardSelected(paths) => format!(
                "Discard unstaged changes to {} selected file(s)? This cannot be undone.",
                paths.len()
            ),
            Confirmation::RevertHunk {
                path, hunk_index, ..
            } => format!(
                "Revert unstaged hunk {} in '{}'? Changes in this hunk will be discarded. \
                 Undo Last Revert can restore them while the file remains unchanged.",
                hunk_index + 1,
                path.display()
            ),
            Confirmation::RevertLine {
                path,
                expected_line,
                ..
            } => format!(
                "Revert this unstaged line in '{}'?\n{}",
                path.display(),
                expected_line
            ),
            Confirmation::RevertLines { path, changes, .. } => format!(
                "Revert {} selected unstaged lines in '{}'? Changes on these lines will be \
                 discarded. Undo Last Revert can restore the entire selection while the file \
                 remains unchanged.",
                changes.len(),
                path.display()
            ),
            Confirmation::DeleteBranch(branch) => format!(
                "Delete local branch '{branch}'? Git will refuse if it has unmerged commits."
            ),
            Confirmation::ResetHard => {
                "Reset to HEAD? ALL uncommitted indexed and working-tree changes will be lost."
                    .to_owned()
            }
            Confirmation::RemoveRemote(name) => format!(
                "Remove remote '{name}' and its remote-tracking branches? \
                 Local branches and files are kept. The remote server is not changed."
            ),
            Confirmation::DeleteTag(name) => format!(
                "Delete local tag '{name}'? This cannot be undone here. Remote tags are unchanged."
            ),
            Confirmation::PushTag { remote, name } => format!(
                "Push local tag '{name}' to '{remote}'? Existing remote tags are not force-replaced."
            ),
            Confirmation::DeleteRemoteTag { remote, name } => format!(
                "Delete tag '{name}' from remote '{remote}'? This changes the server and cannot \
                 be undone here. Local tags and branches are kept."
            ),
            Confirmation::AbortMerge => format!(
                "Abort the merge on '{}'? This discards conflict-resolution work.",
                self.head
            ),
            Confirmation::Push {
                remote,
                branch,
                set_upstream,
                force_with_lease,
            } => format!(
                "Push '{branch}' to '{remote}'?{}",
                if *force_with_lease {
                    " This is a force-with-lease push and may replace commits that have not been fetched; fetch first to update lease protection.".to_owned()
                } else if *set_upstream {
                    format!(" '{remote}/{branch}' will become its upstream branch.")
                } else {
                    String::new()
                }
            ),
            Confirmation::ResolveConflict {
                path,
                side,
                index_only,
            } => {
                if *index_only {
                    format!(
                        "Record {} for '{}' in the index, or remove its entry if that side deleted it? \
                         The nested checkout and local edits stay unchanged and may differ from the selected commit. \
                         File/submodule type conflicts require manual Git resolution.",
                        conflict_side_label(*side),
                        path.display()
                    )
                } else {
                    format!(
                        "Replace '{}' with {}? Edits made to the conflicted file are lost.",
                        path.display(),
                        conflict_side_label(*side)
                    )
                }
            }
            Confirmation::RunMergeTool(path) => format!(
                "Open the configured GUI merge tool for '{}'? It may edit the working file and \
                 Git may stage its result. Review the file and index afterwards.",
                path.display()
            ),
            Confirmation::StageWithMarkers(path) => format!(
                "'{}' still contains conflict markers. Stage it and mark the conflict resolved anyway?",
                path.display()
            ),
            Confirmation::StageAllWithConflicts(count) => format!(
                "Stage all changes? {count} conflicted file(s) will be marked resolved as they are now."
            ),
            Confirmation::StageSelectedWithConflicts(paths) => format!(
                "Stage {} selected file(s)? Conflicted files will be marked resolved as they are now.",
                paths.len()
            ),
            Confirmation::StageUntracked(count) => format!(
                "Stage {count} untracked file(s)? Choose tracked-only to leave them unstaged."
            ),
            Confirmation::CompressDatabase => {
                "Compress the object database? This may take a while and rewrites repository storage."
                    .to_owned()
            }
            Confirmation::DeleteRemoteBranches {
                remote,
                branches,
                merged_into,
            } => format!(
                "Delete {} branch(es) from remote '{remote}'{}? Recovering deleted branches may be difficult.",
                branches.len(),
                merged_into
                    .as_ref()
                    .map(|branch| format!(" only after verifying they are merged into '{branch}'"))
                    .unwrap_or_default()
            ),
            Confirmation::Commit { .. } => "You are about to commit on a detached HEAD. \
                 Switching to another branch can make this commit difficult to find later. \
                 Create a branch first, or confirm to commit anyway."
                .to_owned(),
            Confirmation::RunTool { tool, .. } => tool
                .config
                .prompt
                .clone()
                .unwrap_or_else(|| format!("Run Command: {}", tool.config.command)),
        };
        let mut args = match &confirmation {
            Confirmation::RunTool { args, .. } => args.clone(),
            _ => String::new(),
        };
        let mut revision = match &confirmation {
            Confirmation::RunTool { revision, .. } => revision.clone(),
            _ => String::new(),
        };
        let mut response = None;
        let busy = self.operation_running();
        let title = match &confirmation {
            Confirmation::RunTool { tool, .. } => tool
                .config
                .title
                .clone()
                .unwrap_or_else(|| format!("Run Git GUI tool: {}", tool.display_name)),
            _ => "Confirm action".to_owned(),
        };
        egui::Window::new(title)
            .collapsible(false)
            .resizable(false)
            .show(context, |ui| {
                ui.label(prompt);
                if let Confirmation::Push {
                    force_with_lease, ..
                } = &mut confirmation
                {
                    ui.checkbox(
                        force_with_lease,
                        "Force with lease (replace non-fast-forward remote history)",
                    );
                    ui.label(
                        "Fetch first to reduce the risk of overwriting unseen remote commits.",
                    );
                }
                if let Confirmation::RunTool { tool, .. } = &confirmation {
                    if let Some(label) = tool.config.arg_prompt.as_deref() {
                        let label = if matches!(
                            label.to_ascii_lowercase().as_str(),
                            "yes" | "true" | "1"
                        ) {
                            "Arguments"
                        } else {
                            label
                        };
                        ui.horizontal(|ui| {
                            ui.label(label);
                            ui.text_edit_singleline(&mut args);
                        });
                    }
                    if let Some(label) = tool.config.rev_prompt.as_deref() {
                        let label = if matches!(
                            label.to_ascii_lowercase().as_str(),
                            "yes" | "true" | "1"
                        ) {
                            "Revision"
                        } else {
                            label
                        };
                        let label = if tool.config.rev_unmerged {
                            format!("{label} (unmerged revisions)")
                        } else {
                            label.to_owned()
                        };
                        ui.label(label);
                        if tool.config.rev_unmerged {
                            egui::ComboBox::from_id_salt((
                                "unmerged-revision",
                                tool.config.name.as_str(),
                            ))
                            .selected_text(if revision.is_empty() {
                                "Choose an unmerged revision".to_owned()
                            } else {
                                revision
                                    .strip_prefix("refs/heads/")
                                    .or_else(|| revision.strip_prefix("refs/remotes/"))
                                    .or_else(|| revision.strip_prefix("refs/tags/"))
                                    .unwrap_or(&revision)
                                    .to_owned()
                            })
                            .show_ui(ui, |ui| {
                                for candidate in &self.unmerged_revisions {
                                    let label = candidate
                                        .strip_prefix("refs/heads/")
                                        .or_else(|| candidate.strip_prefix("refs/remotes/"))
                                        .or_else(|| candidate.strip_prefix("refs/tags/"))
                                        .unwrap_or(candidate);
                                    if ui.selectable_label(revision == *candidate, label).clicked()
                                    {
                                        revision.clone_from(candidate);
                                    }
                                }
                            });
                            ui.label("Or enter a revision expression:");
                        }
                        ui.text_edit_singleline(&mut revision);
                    }
                }
                ui.horizontal(|ui| {
                    if matches!(&confirmation, Confirmation::StageUntracked(_)) {
                        if ui
                            .add_enabled(!busy, egui::Button::new("Stage tracked only"))
                            .clicked()
                        {
                            response = Some(false);
                        }
                        if ui
                            .add_enabled(!busy, egui::Button::new("Include untracked"))
                            .clicked()
                        {
                            response = Some(true);
                        }
                    } else {
                        if ui.button("Cancel").clicked() {
                            response = Some(false);
                        }
                        let revision_required = matches!(
                            &confirmation,
                            Confirmation::RunTool { tool, .. }
                                if tool.config.rev_prompt.is_some()
                        );
                        if ui
                            .add_enabled(
                                !busy && (!revision_required || !revision.trim().is_empty()),
                                egui::Button::new("Confirm"),
                            )
                            .clicked()
                        {
                            response = Some(true);
                        }
                    }
                });
            });
        if let Confirmation::RunTool {
            args: stored_args,
            revision: stored_revision,
            ..
        } = &mut confirmation
        {
            *stored_args = args;
            *stored_revision = revision;
        }
        if let Some(confirmed) = response {
            self.confirmation = None;
            match confirmation {
                Confirmation::StageUntracked(_) => self.resolve_stage_untracked(confirmed),
                confirmation if confirmed => self.confirm(confirmation),
                _ => {}
            }
        }
    }

    fn confirm(&mut self, confirmation: Confirmation) {
        if matches!(&confirmation, Confirmation::StageAllWithConflicts(_)) {
            self.request_stage_all_with_policy();
            return;
        }
        let operation = match confirmation {
            Confirmation::Discard(path) => GitOperation::Discard(path),
            Confirmation::DiscardSelected(paths) => GitOperation::DiscardSelected(paths),
            Confirmation::RevertHunk {
                path,
                hunk_index,
                expected_patch,
                options,
            } => GitOperation::RevertHunk {
                path,
                hunk_index,
                expected_patch,
                options,
            },
            Confirmation::RevertLine {
                path,
                change_index,
                expected_line,
                options,
            } => GitOperation::RevertLine {
                path,
                change_index,
                expected_line,
                options,
            },
            Confirmation::RevertLines {
                path,
                changes,
                options,
            } => GitOperation::RevertLines {
                path,
                changes,
                options,
            },
            Confirmation::DeleteBranch(branch) => GitOperation::DeleteBranch(branch),
            Confirmation::ResetHard => GitOperation::ResetHard,
            Confirmation::RemoveRemote(name) => GitOperation::RemoveRemote(name),
            Confirmation::DeleteTag(name) => GitOperation::DeleteTag(name),
            Confirmation::PushTag { remote, name } => GitOperation::PushTag { remote, name },
            Confirmation::DeleteRemoteTag { remote, name } => {
                GitOperation::DeleteRemoteTag { remote, name }
            }
            Confirmation::AbortMerge => GitOperation::AbortMerge,
            Confirmation::Push {
                remote,
                set_upstream,
                force_with_lease,
                ..
            } => GitOperation::Push {
                remote,
                set_upstream,
                force_with_lease,
            },
            Confirmation::ResolveConflict {
                path,
                side,
                index_only,
            } => GitOperation::ResolveConflict {
                path,
                side,
                index_only,
            },
            Confirmation::RunMergeTool(path) => GitOperation::RunMergeTool(path),
            Confirmation::StageWithMarkers(path) => GitOperation::Stage(path),
            Confirmation::StageAllWithConflicts(_) => GitOperation::StageAll,
            Confirmation::StageSelectedWithConflicts(paths) => GitOperation::StageSelected(paths),
            Confirmation::StageUntracked(_) => GitOperation::StageAll,
            Confirmation::CompressDatabase => GitOperation::CompressDatabase,
            Confirmation::DeleteRemoteBranches {
                remote,
                branches,
                merged_into,
            } => GitOperation::DeleteRemoteBranches {
                remote,
                branches,
                merged_into,
            },
            Confirmation::Commit { message, amend } => GitOperation::Commit { message, amend },
            Confirmation::RunTool {
                tool,
                filename,
                current_branch,
                args,
                revision,
            } => GitOperation::RunTool {
                config: tool.config,
                display_name: tool.display_name,
                command: tool.command,
                filename,
                current_branch,
                args,
                revision,
            },
        };
        self.start_operation(operation);
    }
}

fn tracking_branch_name(tracking_ref: &str) -> Option<&str> {
    tracking_ref
        .strip_prefix("refs/remotes/")?
        .split_once('/')
        .map(|(_, branch)| branch)
        .filter(|branch| !branch.is_empty())
}

fn open_repository_url(repository: &Repository, url: &str) -> io::Result<()> {
    let configured = repository.browser_command()?;
    if configured.trim().is_empty() {
        #[cfg(windows)]
        background_command("cmd")
            .args(["/C", "start", "", url])
            .spawn()?;
        #[cfg(target_os = "macos")]
        background_command("open").arg(url).spawn()?;
        #[cfg(all(not(windows), not(target_os = "macos")))]
        background_command("xdg-open").arg(url).spawn()?;
        return Ok(());
    }

    let command = parse_browser_command(&configured)?;
    let Some((program, arguments)) = command.split_first() else {
        return Ok(());
    };
    background_command(program)
        .args(arguments)
        .arg(url)
        .current_dir(repository.root())
        .spawn()?;
    Ok(())
}

fn parse_browser_command(spec: &str) -> io::Result<Vec<String>> {
    let spec = spec.trim();
    if spec.is_empty() {
        return Ok(Vec::new());
    }
    if Path::new(spec).is_file() {
        return Ok(vec![spec.to_owned()]);
    }
    let first = spec.chars().next().unwrap_or_default();
    if matches!(first, '"' | '\'') {
        let close = spec[1..].find(first).ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "gui.browser has an unterminated quoted command path",
            )
        })? + 1;
        let program = &spec[1..close];
        let remainder = spec[close + 1..].trim();
        let mut arguments = vec![program.to_owned()];
        if !remainder.is_empty() {
            arguments.extend(parse_simple_command_arguments(remainder)?);
        }
        return Ok(arguments);
    }
    parse_simple_command_arguments(spec)
}

fn parse_simple_command_arguments(value: &str) -> io::Result<Vec<String>> {
    let mut arguments = Vec::new();
    let mut current = String::new();
    let mut quote = None;
    let mut escaped = false;
    let mut active = false;
    for character in value.chars() {
        if escaped {
            current.push(character);
            escaped = false;
            active = true;
        } else if character == '\\' && quote != Some('\'') {
            escaped = true;
            active = true;
        } else if let Some(expected) = quote {
            if character == expected {
                quote = None;
            } else {
                current.push(character);
            }
            active = true;
        } else {
            match character {
                '"' | '\'' => {
                    quote = Some(character);
                    active = true;
                }
                whitespace if whitespace.is_whitespace() => {
                    if active {
                        arguments.push(std::mem::take(&mut current));
                        active = false;
                    }
                }
                _ => {
                    current.push(character);
                    active = true;
                }
            }
        }
    }
    if escaped || quote.is_some() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "gui.browser contains an incomplete quote or escape",
        ));
    }
    if active {
        arguments.push(current);
    }
    if arguments.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "gui.browser does not contain a command",
        ));
    }
    Ok(arguments)
}

fn expand_tabs(text: &str, tab_size: u8) -> String {
    let tab_size = usize::from(tab_size.max(1));
    let mut expanded = String::with_capacity(text.len());
    let mut column = 0;
    for character in text.chars() {
        if character == '\t' {
            let spaces = tab_size - column % tab_size;
            expanded.extend(std::iter::repeat_n(' ', spaces));
            column += spaces;
        } else {
            expanded.push(character);
            column = if character == '\n' { 0 } else { column + 1 };
        }
    }
    expanded
}

impl GitGuiApp {
    #[cfg(test)]
    fn new(repository: Repository) -> Self {
        let mut app = Self::empty(None);
        app.tabs.push(RepoTab::new(repository));
        app
    }

    fn empty(session_file: Option<PathBuf>) -> Self {
        Self {
            tabs: Vec::new(),
            active_tab: 0,
            window_title: "Git GUI Rust - egui".to_owned(),
            window_focused: None,
            window_was_focused: false,
            tab_grouping: TabGrouping::default(),
            open_path: String::new(),
            open_error: String::new(),
            session_file,
            recent_repositories: Vec::new(),
            recent_repository_limit: 10,
            show_untracked: true,
            autosize_file_lists: true,
            stage_untracked: StageUntrackedPolicy::Ask,
            diff_context_lines: 3,
            diff_whole_file: false,
            textconv_enabled: true,
            chooser: None,
            options: None,
            citool_mode: false,
            citool_result: None,
            automation: None,
            rescan_counts: RescanCounts::default(),
        }
    }

    fn from_startup_paths(
        command_line_paths: Vec<PathBuf>,
        fallback_path: PathBuf,
        session_file: Option<PathBuf>,
        options: Result<GlobalOptions, String>,
    ) -> io::Result<Self> {
        let mut app = Self::empty(session_file);
        let explicit_paths = !command_line_paths.is_empty();
        let options = if explicit_paths {
            GlobalOptions::default()
        } else {
            match options {
                Ok(options) => options,
                Err(error) => {
                    app.open_error = format!("Could not read startup options: {error}");
                    GlobalOptions::default()
                }
            }
        };
        app.recent_repository_limit = options.max_recent_repositories;
        app.show_untracked = options.show_untracked;
        app.autosize_file_lists = options.autosize_file_lists;
        app.stage_untracked = options.stage_untracked;
        app.diff_context_lines = options.diff_context_lines;
        app.diff_whole_file = options.diff_whole_file;
        app.textconv_enabled = options.textconv_enabled;
        let restore_tabs = !explicit_paths && options.restore_tabs;
        let saved_session = if explicit_paths {
            None
        } else if let Some(path) = app.session_file.as_deref() {
            match read_session_file(path) {
                Ok(session) => session,
                Err(error) => {
                    app.open_error = format!("Could not restore session: {error}");
                    None
                }
            }
        } else {
            None
        };
        if let Some(session) = saved_session.as_ref() {
            if restore_tabs {
                app.tab_grouping = session.tab_grouping.unwrap_or(if session.group_by_story {
                    TabGrouping::Story
                } else {
                    TabGrouping::None
                });
            }
            app.recent_repositories =
                merge_recent_repositories(&session.recent_repositories, &session.repositories);
        }
        let active_repository = saved_session
            .as_ref()
            .filter(|_| restore_tabs)
            .map(|session| session.active_repository.clone());
        let paths = if explicit_paths {
            command_line_paths
        } else if restore_tabs {
            if let Some(session) = saved_session.as_ref() {
                session.repositories.iter().map(PathBuf::from).collect()
            } else {
                vec![fallback_path.clone()]
            }
        } else {
            vec![fallback_path.clone()]
        };
        let mut first_error = None;
        for path in paths {
            match app.add_repository_path(&path) {
                Ok(_) => {}
                Err(error) => {
                    if first_error.is_none() {
                        first_error = Some(error.to_string());
                    }
                    app.open_error = format!("Could not open '{}': {error}", path.display());
                }
            }
        }
        if app.tabs.is_empty() && restore_tabs && saved_session.is_some() {
            if let Err(error) = app.add_repository_path(&fallback_path) {
                app.open_error = format!("Could not open '{}': {error}", fallback_path.display());
            }
        }
        if app.tabs.is_empty() {
            if explicit_paths {
                return Err(io::Error::other(first_error.unwrap_or_else(|| {
                    "no valid Git repositories were provided".to_owned()
                })));
            }
            app.open_repository_chooser();
            return Ok(app);
        }
        if restore_tabs {
            if let Some(session) = saved_session.as_ref() {
                for assignment in &session.story_overrides {
                    if !is_valid_story_id(&assignment.story_id) {
                        continue;
                    }
                    if let Some(tab) = app.tabs.iter_mut().find(|tab| {
                        tab.repository.root().to_string_lossy() == assignment.repository
                    }) {
                        tab.set_story_override(Some(assignment.story_id.clone()));
                    }
                }
                for path in &session.expanded_worktrees {
                    if let Some(tab) = app
                        .tabs
                        .iter_mut()
                        .find(|tab| tab.repository.root().to_string_lossy() == *path)
                    {
                        tab.worktrees_expanded = true;
                    }
                }
            }
        }
        if let Some(active_repository) = active_repository {
            let active_path = PathBuf::from(active_repository);
            if let Some(index) = app
                .tabs
                .iter()
                .position(|tab| tab.repository.root() == active_path)
            {
                app.active_tab = index;
            }
        }
        app.persist_session();
        Ok(app)
    }

    fn ui(&mut self, ui: &mut egui::Ui) {
        self.update_window_title(ui.ctx());
        self.observe_window_focus(ui.input(|input| input.focused));
        if self.poll_tab_workers(ui.ctx()) && self.citool_mode {
            if let Some(result) = &self.citool_result {
                result.store(true, Ordering::Release);
            }
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        match ui.input(main_shortcut) {
            Some(MainShortcut::Commit) => {
                if let Some(tab) = self.tabs.get_mut(self.active_tab)
                    && !tab.operation_running()
                {
                    tab.execute(Action::Commit);
                }
            }
            Some(MainShortcut::SignOff) => {
                if let Some(tab) = self.tabs.get_mut(self.active_tab)
                    && !tab.operation_running()
                {
                    tab.execute(Action::SignOff);
                }
            }
            Some(MainShortcut::ToggleSelectedFile) => {
                if let Some(tab) = self.tabs.get_mut(self.active_tab)
                    && !tab.operation_running()
                    && let Some((path, staged)) = tab
                        .selected_file()
                        .map(|(path, staged)| (path.clone(), staged))
                {
                    tab.execute(if staged {
                        Action::Unstage(path)
                    } else {
                        Action::Stage(path)
                    });
                }
            }
            Some(MainShortcut::UnstageSelectedFile) => {
                if let Some(tab) = self.tabs.get_mut(self.active_tab)
                    && !tab.operation_running()
                    && let Some((path, staged)) = tab
                        .selected_file()
                        .map(|(path, staged)| (path.clone(), staged))
                    && staged
                {
                    tab.execute(Action::Unstage(path));
                }
            }
            Some(MainShortcut::StageChangedFiles) => {
                if let Some(tab) = self.tabs.get_mut(self.active_tab)
                    && !tab.operation_running()
                {
                    tab.execute(Action::StageAll);
                }
            }
            Some(MainShortcut::RevertSelectedFile) => {
                if let Some(tab) = self.tabs.get_mut(self.active_tab)
                    && !tab.operation_running()
                {
                    let selected: Vec<_> = tab
                        .selected_files
                        .iter()
                        .filter(|(_, staged)| !staged)
                        .map(|(path, _)| path.clone())
                        .collect();
                    if !selected.is_empty() {
                        tab.execute(Action::AskDiscardSelected(selected));
                    } else if let Some((path, staged)) = tab
                        .selected_file()
                        .map(|(path, staged)| (path.clone(), staged))
                        && !staged
                    {
                        tab.execute(Action::AskDiscard(path));
                    }
                }
            }
            Some(MainShortcut::ToggleAmend) => {
                if let Some(tab) = self.tabs.get_mut(self.active_tab)
                    && !tab.operation_running()
                    && !tab.merge_in_progress
                {
                    let next_amend = !tab.amend;
                    tab.execute(Action::SetAmend(next_amend));
                }
            }
            Some(MainShortcut::ShowLessContext) => {
                if let Some(tab) = self.tabs.get_mut(self.active_tab)
                    && tab.diff_context_lines > 0
                {
                    let next = tab.diff_context_lines.saturating_sub(1);
                    let whole_file = tab.diff_whole_file;
                    let ignore_whitespace = tab.ignore_whitespace;
                    tab.execute(Action::SetDiffOptions {
                        context_lines: next,
                        whole_file,
                        ignore_whitespace,
                    });
                }
            }
            Some(MainShortcut::ShowMoreContext) => {
                if let Some(tab) = self.tabs.get_mut(self.active_tab)
                    && tab.diff_context_lines < 99
                {
                    let next = (tab.diff_context_lines + 1).min(99);
                    let whole_file = tab.diff_whole_file;
                    let ignore_whitespace = tab.ignore_whitespace;
                    tab.execute(Action::SetDiffOptions {
                        context_lines: next,
                        whole_file,
                        ignore_whitespace,
                    });
                }
            }
            Some(MainShortcut::NextTab) => {
                if self.tabs.len() > 1 {
                    self.active_tab = (self.active_tab + 1) % self.tabs.len();
                    self.persist_session();
                }
            }
            Some(MainShortcut::PreviousTab) => {
                if self.tabs.len() > 1 {
                    self.active_tab = (self.active_tab + self.tabs.len() - 1) % self.tabs.len();
                    self.persist_session();
                }
            }
            Some(MainShortcut::Rescan) => {
                self.rescan_counts.shortcut += 1;
                if let Some(tab) = self.tabs.get_mut(self.active_tab) {
                    tab.request_rescan();
                }
            }
            Some(MainShortcut::RescanAll) => {
                self.rescan_counts.shortcut_all += 1;
                self.rescan_all_tabs();
            }
            None => {}
        }
        let mut tab_strip_action = TabStripAction::default();
        let mut close_active_tab = false;
        let mut open_repository = false;
        let mut open_recent_path = None;
        let mut open_chooser = false;
        let mut open_options = false;
        let mut rescan_all = false;
        let mut tab_grouping = self.tab_grouping;
        let mut grouping_changed = false;
        let mut open_all_groups = None;
        let mut maintenance_action = None;
        let tab_groups = group_tabs(&self.tabs, tab_grouping);
        egui::Panel::top("repository-tabs")
            .resizable(false)
            .show(ui, |ui| {
                ui.horizontal_top(|ui| {
                    egui::menu::MenuButton::new("Repository")
                        .config(
                            egui::menu::MenuConfig::new()
                                .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside),
                        )
                        .ui(ui, |ui| {
                            if ui.button("Choose Repositories...").clicked() {
                                open_chooser = true;
                                ui.close();
                            }
                            ui.menu_button("Open Recent In New Tab", |ui| {
                                if self.recent_repositories.is_empty() {
                                    ui.add_enabled(
                                        false,
                                        egui::Button::new("(no recent repositories)"),
                                    );
                                } else {
                                    for recent in self.recent_repositories.iter().rev() {
                                        if ui.button(recent).clicked() {
                                            open_recent_path = Some(PathBuf::from(recent));
                                            ui.close();
                                        }
                                    }
                                }
                            });
                            if ui
                                .add_enabled(self.tabs.len() > 1, egui::Button::new("Close Tab"))
                                .clicked()
                            {
                                close_active_tab = true;
                                ui.close();
                            }
                            if ui.button("Rescan All Tabs").clicked() {
                                rescan_all = true;
                                ui.close();
                            }
                            ui.separator();
                            #[cfg(not(windows))]
                            let git_bash_available = false;
                            #[cfg(windows)]
                            let git_bash_available = true;
                            if ui
                                .add_enabled(
                                    !self.tabs.is_empty(),
                                    egui::Button::new("Explore Working Copy"),
                                )
                                .clicked()
                            {
                                maintenance_action = Some(Action::ExploreWorkingCopy);
                                ui.close();
                            }
                            if ui
                                .add_enabled(
                                    !self.tabs.is_empty() && git_bash_available,
                                    egui::Button::new("Git Bash"),
                                )
                                .clicked()
                            {
                                maintenance_action = Some(Action::OpenGitBash);
                                ui.close();
                            }
                            ui.separator();
                            if ui
                                .add_enabled(
                                    !self.tabs.is_empty(),
                                    egui::Button::new(format!(
                                        "Visualize {}'s History",
                                        self.tabs
                                            .get(self.active_tab)
                                            .map(|tab| tab.head.as_str())
                                            .filter(|head| !head.starts_with("HEAD ("))
                                            .unwrap_or("Current Branch")
                                    )),
                                )
                                .clicked()
                            {
                                maintenance_action = Some(Action::VisualizeHistory(
                                    self.tabs.get(self.active_tab).and_then(|tab| {
                                        (!tab.head.is_empty() && !tab.head.starts_with("HEAD ("))
                                            .then(|| tab.head.clone())
                                    }),
                                ));
                                ui.close();
                            }
                            if ui
                                .add_enabled(
                                    !self.tabs.is_empty(),
                                    egui::Button::new("Visualize All Branch History"),
                                )
                                .clicked()
                            {
                                maintenance_action = Some(Action::VisualizeHistory(None));
                                ui.close();
                            }
                            ui.separator();
                            if ui
                                .add_enabled(
                                    !self.tabs.is_empty(),
                                    egui::Button::new("Database Statistics"),
                                )
                                .clicked()
                            {
                                maintenance_action = Some(Action::ShowDatabaseStatistics);
                                ui.close();
                            }
                            if ui
                                .add_enabled(
                                    !self.tabs.is_empty(),
                                    egui::Button::new("Compress Database"),
                                )
                                .clicked()
                            {
                                maintenance_action = Some(Action::AskCompressDatabase);
                                ui.close();
                            }
                            if ui
                                .add_enabled(
                                    !self.tabs.is_empty(),
                                    egui::Button::new("Verify Database"),
                                )
                                .clicked()
                            {
                                maintenance_action = Some(Action::VerifyDatabase);
                                ui.close();
                            }
                            ui.separator();
                            if ui.button("Options...").clicked() {
                                open_options = true;
                                ui.close();
                            }
                            ui.separator();
                            ui.label("Open repository by path:");
                            let path_input = ui.add(
                                egui::TextEdit::singleline(&mut self.open_path)
                                    .desired_width(360.0)
                                    .hint_text("Repository path"),
                            );
                            if ui.button("Open Repository").clicked()
                                || (path_input.lost_focus()
                                    && ui.input(|input| input.key_pressed(egui::Key::Enter)))
                            {
                                open_repository = true;
                                ui.close();
                            }
                        });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                        if ui
                            .add_enabled(!self.tabs.is_empty(), egui::Button::new("Rescan All"))
                            .on_hover_text("Rescan all open repositories (Shift+F5)")
                            .clicked()
                        {
                            rescan_all = true;
                        }
                        for (expand, glyph, tooltip) in [
                            (false, "-", "Collapse All Groups"),
                            (true, "+", "Expand All Groups"),
                        ] {
                            let enabled = tab_grouping != TabGrouping::None
                                && tab_groups.iter().any(|group| {
                                    group.indices.len() > 1
                                        && group.key.as_ref().is_some_and(|key| {
                                            tab_group_state(ui.ctx(), key).is_open() != expand
                                        })
                                });
                            if ui
                                .add_enabled(
                                    enabled,
                                    egui::Button::new(
                                        egui::RichText::new(glyph)
                                            .monospace()
                                            .size(18.0)
                                            .color(egui::Color32::WHITE),
                                    )
                                    .min_size(egui::vec2(22.0, 18.0))
                                    .fill(egui::Color32::from_gray(85))
                                    .corner_radius(0.0),
                                )
                                .on_hover_text(tooltip)
                                .clicked()
                            {
                                open_all_groups = Some(expand);
                            }
                        }
                        ui.menu_button("Tabs", |ui| {
                            ui.label("Group by");
                            for (mode, label) in [
                                (TabGrouping::Repository, "Repository"),
                                (TabGrouping::Story, "Story"),
                                (TabGrouping::None, "None"),
                            ] {
                                if ui.radio_value(&mut tab_grouping, mode, label).changed() {
                                    grouping_changed = true;
                                    ui.close();
                                }
                            }
                            ui.separator();
                            if ui
                                .add_enabled(self.tabs.len() > 1, egui::Button::new("Close Tab"))
                                .clicked()
                            {
                                close_active_tab = true;
                                ui.close();
                            }
                        });
                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Min), |ui| {
                            egui::ScrollArea::horizontal()
                                .id_salt(("repository-tab-strip", tab_grouping))
                                .max_height(ui.spacing().interact_size.y + 12.0)
                                .auto_shrink([false, true])
                                .show(ui, |ui| {
                                    ui.horizontal(|ui| {
                                        let can_close = self.tabs.len() > 1;
                                        for group in &tab_groups {
                                            if let Some(key) = &group.key {
                                                show_tab_group(
                                                    ui,
                                                    key,
                                                    &group.indices,
                                                    &self.tabs,
                                                    self.active_tab,
                                                    open_all_groups,
                                                    &mut tab_strip_action,
                                                );
                                            } else {
                                                for &index in &group.indices {
                                                    let tab = &self.tabs[index];
                                                    let response = repository_tab_button(
                                                        ui,
                                                        tab,
                                                        index == self.active_tab,
                                                    );
                                                    attach_tab_interactions(
                                                        &response,
                                                        index,
                                                        tab,
                                                        can_close,
                                                        tab_grouping == TabGrouping::None,
                                                        &mut tab_strip_action,
                                                    );
                                                }
                                            }
                                        }
                                    });
                                });
                        });
                    });
                });
                if !self.open_error.is_empty() {
                    ui.label(&self.open_error);
                }
            });

        if let Some(index) = tab_strip_action.selected_tab {
            if self.active_tab != index {
                self.active_tab = index;
                self.persist_session();
            }
        }
        if let Some((source, target)) = tab_strip_action.reorder_tab {
            self.reorder_tab(source, target);
        }
        if let Some(index) = tab_strip_action.open_worktrees_for_tab {
            if let Some(tab) = self.tabs.get_mut(index) {
                tab.worktrees_expanded = true;
                self.active_tab = index;
                self.persist_session();
            }
        }
        if let Some((index, story_override)) = tab_strip_action.story_override_for_tab {
            if let Some(tab) = self.tabs.get_mut(index) {
                tab.set_story_override(story_override);
                self.persist_session();
            }
        }
        if let Some(error) = tab_strip_action.story_error {
            if let Some(tab) = self.tabs.get_mut(self.active_tab) {
                tab.status_message = error;
            }
        }
        if grouping_changed {
            self.tab_grouping = tab_grouping;
            self.rescan_all_tabs();
            self.persist_session();
        }
        if let Some(index) = tab_strip_action.close_tab {
            self.close_tab(index);
        } else if close_active_tab {
            self.close_active_tab();
        }
        if let Some(recent_path) = open_recent_path {
            match self.add_repository_path(&recent_path) {
                Ok(index) => {
                    self.active_tab = index;
                    self.open_error.clear();
                    self.persist_session();
                }
                Err(error) => self.open_error = error.to_string(),
            }
        }
        if open_repository {
            self.open_repository_tab();
        }
        if open_chooser {
            self.open_repository_chooser();
        }
        if open_options {
            self.open_options();
        }
        if rescan_all {
            self.rescan_counts.menu_all += 1;
            self.rescan_all_tabs();
        }
        if let Some(action) = maintenance_action {
            if let Some(tab) = self.tabs.get_mut(self.active_tab) {
                tab.execute(action);
            }
        }
        self.show_options(ui.ctx());
        if let Some(tab) = self.tabs.get_mut(self.active_tab) {
            let tab_result = tab.ui(ui);
            if tab_result.story_override_changed || tab_result.worktrees_expanded_changed {
                self.persist_session();
            }
            if let Some(path) = tab_result.open_submodule {
                self.open_submodule_tab(&path);
            }
            if let Some(path) = tab_result.open_worktree {
                match self.add_repository_path(&path) {
                    Ok(index) => {
                        self.active_tab = index;
                        self.persist_session();
                    }
                    Err(error) => self.open_error = error.to_string(),
                }
            }
        } else {
            egui::CentralPanel::default().show(ui, |ui| {
                ui.heading("Choose a Git repository");
            });
        }
        self.show_repository_chooser(ui.ctx());
    }

    fn poll_tab_workers(&mut self, context: &egui::Context) -> bool {
        let mut commit_succeeded = false;
        for tab in &mut self.tabs {
            commit_succeeded |= tab.poll_operation(context);
            tab.poll_branches(context);
            tab.poll_commits(context);
        }
        commit_succeeded
    }

    fn rescan_all_tabs(&mut self) {
        for tab in &mut self.tabs {
            tab.request_rescan();
        }
    }

    fn update_window_title(&mut self, context: &egui::Context) {
        let title = repository_window_title(
            self.tabs
                .get(self.active_tab)
                .map(|tab| tab.repository.root()),
        );
        if self.window_title != title {
            self.window_title.clone_from(&title);
            context.send_viewport_cmd(egui::ViewportCommand::Title(title));
        }
    }

    fn observe_window_focus(&mut self, focused: bool) {
        // A window that starts unfocused has just loaded its tabs; its first focus
        // is not a return from another application.
        let regained_focus =
            self.window_was_focused && self.window_focused == Some(false) && focused;
        self.window_focused = Some(focused);
        self.window_was_focused |= focused;
        if regained_focus {
            self.rescan_counts.window_focus += 1;
            self.rescan_all_tabs();
        }
    }

    fn automation_state(&self) -> AutomationAppState<'_> {
        AutomationAppState {
            active_tab: self.active_tab,
            rescans: self.rescan_counts,
            tabs: self
                .tabs
                .iter()
                .map(|tab| AutomationTabState {
                    root: tab.repository.root().display().to_string(),
                    head: &tab.head,
                    staged: tab
                        .statuses
                        .iter()
                        .filter(|status| status.is_staged())
                        .count(),
                    unstaged: tab
                        .statuses
                        .iter()
                        .filter(|status| {
                            status.is_unstaged() && is_status_visible(status, tab.show_untracked)
                        })
                        .count(),
                    operation_running: tab.operation_running(),
                    refreshes_started: tab.refreshes_started,
                    status_message: &tab.status_message,
                    commit_message: &tab.commit_message,
                })
                .collect(),
        }
    }

    fn open_options(&mut self) {
        if self.options.is_some() {
            return;
        }
        let repository_root = self
            .tabs
            .get(self.active_tab)
            .map(|tab| tab.repository.root().to_path_buf());
        let load_repository_root = repository_root.clone();
        let (sender, receiver) = mpsc::channel();
        thread::spawn(move || {
            let result = read_global_options().and_then(|global| {
                let repository_options = load_repository_root
                    .as_deref()
                    .map(|root| read_repository_options(root, &global))
                    .transpose()?;
                let repository_spelling_dictionary = load_repository_root
                    .as_deref()
                    .map(read_repository_spelling_dictionary)
                    .transpose()?;
                let repository_merge_tool = load_repository_root
                    .as_deref()
                    .map(|root| read_merge_tool(Some(root), false))
                    .transpose()?;
                let repository_diff_options = load_repository_root
                    .as_deref()
                    .map(|root| read_scoped_string_setting(root, "gui.diffopts"))
                    .transpose()?;
                let repository_new_branch_template = load_repository_root
                    .as_deref()
                    .map(|root| read_scoped_string_setting(root, "gui.newbranchtemplate"))
                    .transpose()?;
                let repository_browser_command = load_repository_root
                    .as_deref()
                    .map(|root| read_scoped_string_setting(root, "gui.browser"))
                    .transpose()?;
                let repository_user_name = load_repository_root
                    .as_deref()
                    .map(|root| read_scoped_string_setting(root, "user.name"))
                    .transpose()?;
                let repository_user_email = load_repository_root
                    .as_deref()
                    .map(|root| read_scoped_string_setting(root, "user.email"))
                    .transpose()?;
                Ok(OptionsData {
                    global,
                    repository_options,
                    repository_spelling_dictionary,
                    repository_merge_tool,
                    repository_diff_options,
                    repository_new_branch_template,
                    repository_browser_command,
                    repository_user_name,
                    repository_user_email,
                })
            });
            let _ = sender.send(result.map_err(|error| error.to_string()));
        });
        self.options = Some(OptionsDialog {
            max_recent_repositories: None,
            restore_tabs: None,
            show_untracked: None,
            autosize_file_lists: None,
            stage_untracked: None,
            diff_context_lines: None,
            diff_whole_file: None,
            textconv_enabled: None,
            warn_detached_commit: None,
            prune_during_fetch: None,
            match_tracking_branch: None,
            trust_modification_time: None,
            fast_copy_blame: None,
            copy_blame_threshold: None,
            blame_history_context: None,
            tab_size: None,
            merge_summary: None,
            merge_verbosity: None,
            merge_diffstat: None,
            merge_tool: None,
            diff_options: None,
            commit_message_width: None,
            new_branch_template: None,
            browser_command: None,
            user_name: None,
            user_email: None,
            spelling_dictionary: None,
            ui_font: None,
            diff_font: None,
            repository_root,
            repository_options: None,
            repository_spelling_dictionary: None,
            repository_merge_tool: None,
            repository_diff_options: None,
            repository_new_branch_template: None,
            repository_browser_command: None,
            repository_user_name: None,
            repository_user_email: None,
            receiver: Some(receiver),
            saving: false,
            error: String::new(),
        });
    }

    fn show_options(&mut self, context: &egui::Context) {
        let mut saved_options = None;
        let mut save_options = None;
        let mut should_close = false;
        let Some(dialog) = &mut self.options else {
            return;
        };
        match dialog.receiver.as_ref().map(Receiver::try_recv) {
            Some(Ok(result)) => {
                dialog.receiver = None;
                if dialog.saving {
                    match result {
                        Ok(options) => {
                            saved_options = Some(options);
                            should_close = true;
                        }
                        Err(error) => {
                            dialog.saving = false;
                            dialog.error = error;
                        }
                    }
                } else {
                    match result {
                        Ok(options) => {
                            dialog.max_recent_repositories =
                                Some(options.global.max_recent_repositories);
                            dialog.restore_tabs = Some(options.global.restore_tabs);
                            dialog.show_untracked = Some(options.global.show_untracked);
                            dialog.autosize_file_lists = Some(options.global.autosize_file_lists);
                            dialog.stage_untracked = Some(options.global.stage_untracked);
                            dialog.diff_context_lines = Some(options.global.diff_context_lines);
                            dialog.diff_whole_file = Some(options.global.diff_whole_file);
                            dialog.textconv_enabled = Some(options.global.textconv_enabled);
                            dialog.warn_detached_commit = Some(options.global.warn_detached_commit);
                            dialog.prune_during_fetch = Some(options.global.prune_during_fetch);
                            dialog.match_tracking_branch =
                                Some(options.global.match_tracking_branch);
                            dialog.trust_modification_time =
                                Some(options.global.trust_modification_time);
                            dialog.fast_copy_blame = Some(options.global.fast_copy_blame);
                            dialog.copy_blame_threshold = Some(options.global.copy_blame_threshold);
                            dialog.blame_history_context =
                                Some(options.global.blame_history_context);
                            dialog.tab_size = Some(options.global.tab_size);
                            dialog.merge_summary = Some(options.global.merge_summary);
                            dialog.merge_verbosity = Some(options.global.merge_verbosity);
                            dialog.merge_diffstat = Some(options.global.merge_diffstat);
                            dialog.merge_tool = Some(options.global.merge_tool);
                            dialog.diff_options = Some(options.global.diff_options);
                            dialog.commit_message_width = Some(options.global.commit_message_width);
                            dialog.new_branch_template = Some(options.global.new_branch_template);
                            dialog.browser_command = Some(options.global.browser_command);
                            dialog.user_name = Some(options.global.user_name);
                            dialog.user_email = Some(options.global.user_email);
                            dialog.spelling_dictionary = Some(options.global.spelling_dictionary);
                            dialog.ui_font = Some(options.global.ui_font);
                            dialog.diff_font = Some(options.global.diff_font);
                            dialog.repository_spelling_dictionary =
                                options.repository_spelling_dictionary;
                            dialog.repository_options = options.repository_options;
                            dialog.repository_merge_tool = options.repository_merge_tool;
                            dialog.repository_diff_options = options.repository_diff_options;
                            dialog.repository_new_branch_template =
                                options.repository_new_branch_template;
                            dialog.repository_browser_command = options.repository_browser_command;
                            dialog.repository_user_name = options.repository_user_name;
                            dialog.repository_user_email = options.repository_user_email;
                        }
                        Err(error) => {
                            dialog.max_recent_repositories = Some(10);
                            dialog.restore_tabs = Some(true);
                            dialog.show_untracked = Some(true);
                            dialog.autosize_file_lists = Some(true);
                            dialog.stage_untracked = Some(StageUntrackedPolicy::Ask);
                            dialog.diff_context_lines = Some(3);
                            dialog.diff_whole_file = Some(false);
                            dialog.textconv_enabled = Some(true);
                            dialog.warn_detached_commit = Some(true);
                            dialog.prune_during_fetch = Some(false);
                            dialog.match_tracking_branch = Some(false);
                            dialog.trust_modification_time = Some(false);
                            dialog.fast_copy_blame = Some(false);
                            dialog.copy_blame_threshold = Some(40);
                            dialog.blame_history_context = Some(7);
                            dialog.tab_size = Some(8);
                            dialog.merge_summary = Some(false);
                            dialog.merge_verbosity = Some(2);
                            dialog.merge_diffstat = Some(true);
                            dialog.merge_tool = Some(String::new());
                            dialog.diff_options = Some(String::new());
                            dialog.commit_message_width = Some(75);
                            dialog.new_branch_template = Some(String::new());
                            dialog.browser_command = Some(String::new());
                            dialog.user_name = Some(String::new());
                            dialog.user_email = Some(String::new());
                            dialog.spelling_dictionary = Some(String::new());
                            dialog.ui_font = Some(ConfiguredFont::ui_default());
                            dialog.diff_font = Some(ConfiguredFont::diff_default());
                            dialog.error = error;
                        }
                    }
                }
            }
            Some(Err(TryRecvError::Disconnected)) => {
                dialog.receiver = None;
                dialog.saving = false;
                dialog.error = "Options worker stopped unexpectedly.".to_owned();
            }
            Some(Err(TryRecvError::Empty)) => {
                context.request_repaint_after(Duration::from_millis(100));
            }
            None => {}
        }

        let mut open = true;
        let mut restore_defaults = false;
        let save_from_keyboard =
            context.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Enter));
        let cancel_from_keyboard =
            context.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
        egui::Window::new("Options")
            .open(&mut open)
            .resizable(true)
            .min_width(720.0)
            .default_width(880.0)
            .default_height(720.0)
            .show(context, |ui| {
                let content_height = (ui.available_height() - 52.0).max(160.0);
                egui::ScrollArea::vertical()
                    .id_salt("options-content")
                    .max_height(content_height)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        if let (
                    Some(limit),
                    Some(restore_tabs),
                    Some(show_untracked),
                    Some(autosize_file_lists),
                    Some(stage_untracked),
                    Some(diff_context_lines),
                    Some(diff_whole_file),
                    Some(textconv_enabled),
                    Some(warn_detached_commit),
                    Some(prune_during_fetch),
                    Some(match_tracking_branch),
                    Some(trust_modification_time),
                    Some(fast_copy_blame),
                    Some(copy_blame_threshold),
                    Some(blame_history_context),
                    Some(tab_size),
                    Some(merge_summary),
                    Some(merge_verbosity),
                    Some(merge_diffstat),
                    Some(merge_tool),
                    Some(diff_options),
                    Some(commit_message_width),
                    Some(new_branch_template),
                    Some(browser_command),
                    Some(user_name),
                    Some(user_email),
                    Some(spelling_dictionary),
                    Some(ui_font),
                    Some(diff_font),
                        ) = (
                    &mut dialog.max_recent_repositories,
                    &mut dialog.restore_tabs,
                    &mut dialog.show_untracked,
                    &mut dialog.autosize_file_lists,
                    &mut dialog.stage_untracked,
                    &mut dialog.diff_context_lines,
                    &mut dialog.diff_whole_file,
                    &mut dialog.textconv_enabled,
                    &mut dialog.warn_detached_commit,
                    &mut dialog.prune_during_fetch,
                    &mut dialog.match_tracking_branch,
                    &mut dialog.trust_modification_time,
                    &mut dialog.fast_copy_blame,
                    &mut dialog.copy_blame_threshold,
                    &mut dialog.blame_history_context,
                    &mut dialog.tab_size,
                    &mut dialog.merge_summary,
                    &mut dialog.merge_verbosity,
                    &mut dialog.merge_diffstat,
                    &mut dialog.merge_tool,
                    &mut dialog.diff_options,
                    &mut dialog.commit_message_width,
                    &mut dialog.new_branch_template,
                    &mut dialog.browser_command,
                    &mut dialog.user_name,
                    &mut dialog.user_email,
                    &mut dialog.spelling_dictionary,
                    &mut dialog.ui_font,
                    &mut dialog.diff_font,
                        ) {
                    let mut show_global = |ui: &mut egui::Ui| {
                        ui.group(|ui| {
                            ui.set_min_width(390.0);
                    ui.heading("Global (All Repositories)");
                    ui.horizontal(|ui| {
                        ui.label("Maximum recent repositories");
                        ui.add(egui::DragValue::new(limit).range(0..=100));
                    });
                    ui.checkbox(restore_tabs, "Reopen tabs from last session");
                    ui.label("Tab restoration applies the next time Git GUI starts.");
                    ui.checkbox(show_untracked, "Show untracked files");
                    ui.checkbox(autosize_file_lists, "Autosize file lists");
                    egui::ComboBox::from_id_salt("stage-untracked-policy")
                        .selected_text(match stage_untracked {
                            StageUntrackedPolicy::Yes => "Yes",
                            StageUntrackedPolicy::No => "No",
                            StageUntrackedPolicy::Ask => "Ask",
                        })
                        .show_ui(ui, |ui| {
                            ui.selectable_value(
                                stage_untracked,
                                StageUntrackedPolicy::Yes,
                                "Stage untracked files",
                            );
                            ui.selectable_value(
                                stage_untracked,
                                StageUntrackedPolicy::No,
                                "Do not stage untracked files",
                            );
                            ui.selectable_value(
                                stage_untracked,
                                StageUntrackedPolicy::Ask,
                                "Ask before staging",
                            );
                        });
                    ui.horizontal(|ui| {
                        ui.label("Diff context lines");
                        ui.add(egui::DragValue::new(diff_context_lines).range(0..=99));
                    });
                    ui.checkbox(diff_whole_file, "Always show entire file in diff");
                    ui.checkbox(textconv_enabled, "Use textconv for diffs and blames");
                    ui.label("Repository-local gui.textconv overrides this global setting.");
                    ui.checkbox(
                        warn_detached_commit,
                        "Warn before committing on a detached HEAD",
                    );
                    ui.checkbox(
                        prune_during_fetch,
                        "Prune tracking branches during fetch",
                    );
                    ui.checkbox(
                        match_tracking_branch,
                        "Match tracking branch names when creating branches",
                    );
                    ui.checkbox(
                        trust_modification_time,
                        "Trust file modification timestamps",
                    );
                    ui.checkbox(
                        fast_copy_blame,
                        "Blame copy detection only on changed files",
                    );
                    ui.horizontal(|ui| {
                        ui.label("Minimum letters for blame copy");
                        ui.add(egui::DragValue::new(copy_blame_threshold).range(20..=200));
                    });
                    ui.horizontal(|ui| {
                        ui.label("Blame history radius (days)");
                        ui.add(
                            egui::DragValue::new(blame_history_context).range(0..=300),
                        );
                    });
                    ui.horizontal(|ui| {
                        ui.label("Tab spacing");
                        ui.add(egui::DragValue::new(tab_size).range(1..=99));
                    });
                    ui.checkbox(merge_summary, "Summarize merge commits");
                    ui.horizontal(|ui| {
                        ui.label("Merge verbosity");
                        ui.add(egui::DragValue::new(merge_verbosity).range(1..=5));
                    });
                    ui.checkbox(merge_diffstat, "Show diffstat after merge");
                    ui.horizontal(|ui| {
                        ui.label("Merge tool");
                        ui.add(
                            egui::TextEdit::singleline(merge_tool)
                                .hint_text("Git default")
                                .desired_width(200.0),
                        );
                    });
                    ui.horizontal(|ui| {
                        ui.label("Additional diff parameters");
                        ui.add(
                            egui::TextEdit::singleline(diff_options)
                                .hint_text("Optional Git diff arguments")
                                .desired_width(240.0),
                        );
                    });
                    ui.horizontal(|ui| {
                        ui.label("Commit message text width");
                        ui.add(egui::DragValue::new(commit_message_width).range(0..=99));
                    });
                    ui.horizontal(|ui| {
                        ui.label("New branch template");
                        ui.add(
                            egui::TextEdit::singleline(new_branch_template)
                                .hint_text("Optional branch name prefix")
                                .desired_width(240.0),
                        );
                    });
                    ui.horizontal(|ui| {
                        ui.label("Web browser command");
                        ui.add(
                            egui::TextEdit::singleline(browser_command)
                                .hint_text("System default")
                                .desired_width(240.0),
                        );
                    });
                        ui.horizontal(|ui| {
                            ui.label("User name");
                            ui.add(
                                egui::TextEdit::singleline(user_name)
                                    .hint_text("Git default / environment")
                                    .desired_width(240.0),
                            );
                        });
                        ui.horizontal(|ui| {
                            ui.label("Email address");
                            ui.add(
                                egui::TextEdit::singleline(user_email)
                                    .hint_text("Git default / environment")
                                    .desired_width(240.0),
                            );
                        });
                    ui.horizontal(|ui| {
                        ui.label("Spelling dictionary");
                        ui.add(
                            egui::TextEdit::singleline(spelling_dictionary)
                                .hint_text("Aspell default")
                                .desired_width(200.0),
                        );
                    });
                    ui.label("Blank uses Aspell's default; enter none to disable spelling checks.");
                    show_font_options(ui, "Main font", ui_font);
                    show_font_options(ui, "Diff / Console font", diff_font);
                                });
                    };
                    let mut show_repository = |ui: &mut egui::Ui| {
                                ui.group(|ui| {
                                    ui.set_min_width(390.0);
                                    ui.heading("Repository");
                    if let Some(repository_root) = &dialog.repository_root {
                        ui.label(repository_root.display().to_string());
                        if let Some(repository_options) = &mut dialog.repository_options {
                            show_repository_options(ui, repository_options);
                            ui.separator();
                        }
                        if let Some(repository_dictionary) = &mut dialog.repository_spelling_dictionary {
                            ui.horizontal(|ui| {
                                ui.label("Repository dictionary");
                                ui.add(
                                    egui::TextEdit::singleline(repository_dictionary)
                                        .hint_text("Inherit global")
                                        .desired_width(200.0),
                                );
                            });
                            ui.label("Blank removes the repository override and inherits the global setting.");
                        } else if !dialog.saving && !dialog.error.is_empty() {
                            ui.label("Repository dictionary could not be loaded; it will not be changed.");
                        }
                        if let Some(repository_merge_tool) = &mut dialog.repository_merge_tool {
                            ui.horizontal(|ui| {
                                ui.label("Repository merge tool");
                                ui.add(
                                    egui::TextEdit::singleline(repository_merge_tool)
                                        .hint_text("Inherit global")
                                        .desired_width(200.0),
                                );
                            });
                            ui.label("Blank removes the repository merge.tool override.");
                        }
                        if let Some(repository_diff_options) =
                            &mut dialog.repository_diff_options
                        {
                            ui.horizontal(|ui| {
                                ui.label("Repository diff parameters");
                                ui.add(
                                    egui::TextEdit::singleline(repository_diff_options)
                                        .hint_text("Inherit global")
                                        .desired_width(240.0),
                                );
                            });
                            ui.label("Blank removes the repository gui.diffopts override.");
                        }
                        if let Some(template) = &mut dialog.repository_new_branch_template {
                            ui.horizontal(|ui| {
                                ui.label("Repository branch template");
                                ui.add(
                                    egui::TextEdit::singleline(template)
                                        .hint_text("Inherit global")
                                        .desired_width(240.0),
                                );
                            });
                            ui.label("Blank removes the repository gui.newbranchtemplate override.");
                        }
                        if let Some(command) = &mut dialog.repository_browser_command {
                            ui.horizontal(|ui| {
                                ui.label("Repository browser command");
                                ui.add(
                                    egui::TextEdit::singleline(command)
                                        .hint_text("Inherit global")
                                        .desired_width(240.0),
                                );
                            });
                            ui.label("Blank removes the repository gui.browser override.");
                        }
                        if let Some(name) = &mut dialog.repository_user_name {
                            ui.horizontal(|ui| {
                                ui.label("Repository user name");
                                ui.add(
                                    egui::TextEdit::singleline(name)
                                        .hint_text("Inherit global")
                                        .desired_width(240.0),
                                );
                            });
                        }
                        if let Some(email) = &mut dialog.repository_user_email {
                            ui.horizontal(|ui| {
                                ui.label("Repository email address");
                                ui.add(
                                    egui::TextEdit::singleline(email)
                                        .hint_text("Inherit global")
                                        .desired_width(240.0),
                                );
                            });
                        }
                    } else {
                        ui.label("Open a repository to set local overrides.");
                    }
                                });
                    };
                    if ui.available_width() >= 820.0 {
                        ui.columns(2, |columns| {
                            show_global(&mut columns[0]);
                            show_repository(&mut columns[1]);
                        });
                    } else {
                        show_global(ui);
                        show_repository(ui);
                    }
                        } else {
                            ui.horizontal(|ui| {
                                ui.spinner();
                                ui.label("Loading options...");
                            });
                        }
                        if !dialog.error.is_empty() {
                            ui.colored_label(egui::Color32::LIGHT_RED, &dialog.error);
                        }
                    });
                ui.separator();
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(!dialog.saving, egui::Button::new("Restore Defaults"))
                        .clicked()
                    {
                        restore_defaults = true;
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .add_enabled(!dialog.saving, egui::Button::new("Cancel"))
                            .clicked()
                        {
                            should_close = true;
                        }
                        if ui
                            .add_enabled(
                                !dialog.saving,
                                egui::Button::new(if dialog.saving {
                                    "Saving..."
                                } else {
                                    "Save"
                                }),
                            )
                            .clicked()
                        {
                            save_options = snapshot_options(dialog);
                            if save_options.is_none() {
                                dialog.error = "Options are still loading.".to_owned();
                            }
                        }
                    });
                });
            });

        if restore_defaults {
            restore_options_defaults(dialog);
        }
        if cancel_from_keyboard && !dialog.saving {
            should_close = true;
        } else if save_from_keyboard && !dialog.saving {
            save_options = snapshot_options(dialog);
            if save_options.is_none() {
                dialog.error = "Options are still loading.".to_owned();
            }
        }

        if let Some(options_data) = saved_options {
            let options = options_data.global;
            let repository_options = options_data.repository_options;
            configure_gui_style_with_fonts(context, &options.ui_font, &options.diff_font);
            let limit = options.max_recent_repositories;
            self.recent_repository_limit = limit;
            self.show_untracked = options.show_untracked;
            self.autosize_file_lists = options.autosize_file_lists;
            self.stage_untracked = options.stage_untracked;
            self.diff_context_lines = options.diff_context_lines;
            self.diff_whole_file = options.diff_whole_file;
            self.textconv_enabled = options.textconv_enabled;
            for tab in &mut self.tabs {
                let tab_repository_options = (tab.repository.root()
                    == dialog
                        .repository_root
                        .as_deref()
                        .unwrap_or(tab.repository.root()))
                .then_some(repository_options.as_ref())
                .flatten();
                tab.set_show_untracked(
                    tab_repository_options
                        .map(|options| options.show_untracked)
                        .unwrap_or(options.show_untracked),
                );
                let effective_stage_untracked = tab_repository_options
                    .map(|options| options.stage_untracked)
                    .unwrap_or(options.stage_untracked);
                let effective_diff_context = tab_repository_options
                    .map(|options| options.diff_context_lines)
                    .unwrap_or(options.diff_context_lines);
                let effective_diff_whole_file = tab_repository_options
                    .map(|options| options.diff_whole_file)
                    .unwrap_or(options.diff_whole_file);
                match tab.repository.autosize_file_lists() {
                    Ok(enabled) => tab.autosize_file_lists = enabled,
                    Err(error) => tab.status_message = error.to_string(),
                }
                tab.stage_untracked = effective_stage_untracked;
                tab.refresh_match_tracking_branch();
                match tab.repository.commit_message_width() {
                    Ok(width) => tab.commit_message_width = width,
                    Err(error) => tab.status_message = error.to_string(),
                }
                match tab.repository.tab_size() {
                    Ok(tab_size) => tab.tab_size = tab_size,
                    Err(error) => tab.status_message = error.to_string(),
                }
                match tab.repository.prune_during_fetch() {
                    Ok(prune) => tab.prune_on_fetch = prune,
                    Err(error) => tab.status_message = error.to_string(),
                }
                tab.diff_context_lines = effective_diff_context;
                tab.diff_whole_file = effective_diff_whole_file;
                tab.reload_selected_diff();
            }
            self.recent_repositories =
                limit_recent_repositories(std::mem::take(&mut self.recent_repositories), limit);
            if let Some(chooser) = &mut self.chooser {
                chooser.recent =
                    limit_recent_repositories(std::mem::take(&mut chooser.recent), limit);
                chooser.selected.resize(chooser.recent.len(), false);
                chooser.selected.truncate(chooser.recent.len());
                chooser.recent_receiver = None;
            }
        }
        if should_close || !open {
            self.options = None;
            return;
        }
        if let Some(options) = save_options {
            let (sender, receiver) = mpsc::channel();
            let repository_root = dialog.repository_root.clone();
            let repository_options = dialog.repository_options.clone();
            let repository_spelling_dictionary = dialog.repository_spelling_dictionary.clone();
            let repository_merge_tool = dialog.repository_merge_tool.clone();
            let repository_diff_options = dialog.repository_diff_options.clone();
            let repository_new_branch_template = dialog.repository_new_branch_template.clone();
            let repository_browser_command = dialog.repository_browser_command.clone();
            let repository_user_name = dialog.repository_user_name.clone();
            let repository_user_email = dialog.repository_user_email.clone();
            thread::spawn(move || {
                let result = write_global_options(options.clone()).and_then(|()| {
                    if let (Some(root), Some(repository_options)) =
                        (repository_root.as_deref(), repository_options.as_ref())
                    {
                        write_repository_options(root, &options, repository_options).map_err(
                            |error| {
                                io::Error::other(format!(
                                    "Global options were saved, but repository options could not be saved: {error}"
                                ))
                            },
                        )?;
                    }
                    if let (Some(root), Some(dictionary)) = (
                        repository_root.as_deref(),
                        repository_spelling_dictionary.as_deref(),
                    ) {
                        write_repository_spelling_dictionary(
                            root,
                            dictionary,
                        )
                        .map_err(|error| {
                            io::Error::other(format!(
                                "Global options were saved, but the repository spelling dictionary could not be saved: {error}"
                            ))
                        })?;
                    }
                    if let (Some(root), Some(tool)) =
                        (repository_root.as_deref(), repository_merge_tool.as_deref())
                    {
                        write_merge_tool(Some(root), tool).map_err(|error| {
                            io::Error::other(format!(
                                "Global options were saved, but repository merge.tool could not be saved: {error}"
                            ))
                        })?;
                    }
                    if let (Some(root), Some(options)) =
                        (repository_root.as_deref(), repository_diff_options.as_deref())
                    {
                        write_scoped_string_setting(
                            Some(root),
                            "gui.diffopts",
                            options,
                        )?;
                    }
                    if let (Some(root), Some(template)) = (
                        repository_root.as_deref(),
                        repository_new_branch_template.as_deref(),
                    ) {
                        write_scoped_string_setting(
                            Some(root),
                            "gui.newbranchtemplate",
                            template,
                        )?;
                    }
                    if let (Some(root), Some(command)) = (
                        repository_root.as_deref(),
                        repository_browser_command.as_deref(),
                    ) {
                        write_scoped_string_setting(Some(root), "gui.browser", command)?;
                    }
                    if let (Some(root), Some(name)) =
                        (repository_root.as_deref(), repository_user_name.as_deref())
                    {
                        write_scoped_string_setting(Some(root), "user.name", name)?;
                    }
                    if let (Some(root), Some(email)) =
                        (repository_root.as_deref(), repository_user_email.as_deref())
                    {
                        write_scoped_string_setting(Some(root), "user.email", email)?;
                    }
                    Ok(OptionsData {
                        global: options,
                        repository_options,
                        repository_spelling_dictionary,
                        repository_merge_tool,
                        repository_diff_options,
                        repository_new_branch_template,
                        repository_browser_command,
                        repository_user_name,
                        repository_user_email,
                    })
                })
                    .map_err(|error| error.to_string());
                let _ = sender.send(result);
            });
            if let Some(dialog) = &mut self.options {
                dialog.receiver = Some(receiver);
                dialog.saving = true;
                dialog.error.clear();
            }
        }
    }

    fn open_repository_chooser(&mut self) {
        if self.chooser.is_some() {
            return;
        }
        let recent = limit_recent_repositories(
            self.recent_repositories.clone(),
            self.recent_repository_limit,
        );
        let (sender, receiver) = mpsc::channel();
        thread::spawn(move || {
            let _ =
                sender.send(read_global_recent_repositories().map_err(|error| error.to_string()));
        });
        self.chooser = Some(RepositoryChooser {
            selected: vec![false; recent.len()],
            recent,
            path: String::new(),
            create_path: String::new(),
            clone_source: String::new(),
            clone_path: String::new(),
            clone_recursive: true,
            clone_mode: CloneMode::Standard,
            error: String::new(),
            recent_receiver: Some(receiver),
            open_receiver: None,
            clone_cancellation: None,
            folder_receiver: None,
        });
    }

    fn show_repository_chooser(&mut self, context: &egui::Context) {
        let Some(chooser) = &mut self.chooser else {
            return;
        };
        match chooser.recent_receiver.as_ref().map(Receiver::try_recv) {
            Some(Ok(result)) => {
                chooser.recent_receiver = None;
                match result {
                    Ok(global_recent) => {
                        let previous_len = chooser.recent.len();
                        self.recent_repository_limit = global_recent.limit;
                        self.recent_repositories = limit_recent_repositories(
                            std::mem::take(&mut self.recent_repositories),
                            global_recent.limit,
                        );
                        chooser.recent = limit_recent_repositories(
                            merge_recent_repositories(&chooser.recent, &global_recent.paths),
                            global_recent.limit,
                        );
                        chooser.selected.resize(chooser.recent.len(), false);
                        chooser.selected.truncate(chooser.recent.len());
                        if chooser.recent.len() != previous_len {
                            context.request_repaint();
                        }
                    }
                    Err(error) => chooser.error = error,
                }
            }
            Some(Err(TryRecvError::Disconnected)) => {
                chooser.recent_receiver = None;
                chooser.error = "Recent repositories worker stopped unexpectedly.".to_owned();
            }
            Some(Err(TryRecvError::Empty)) => {
                context.request_repaint_after(Duration::from_millis(100));
            }
            None => {}
        }
        match chooser.folder_receiver.as_ref().map(Receiver::try_recv) {
            Some(Ok((field, folder))) => {
                chooser.folder_receiver = None;
                if let Some(folder) = folder {
                    let path = folder.to_string_lossy().into_owned();
                    match field {
                        ChooserFolder::Open => chooser.path = path,
                        ChooserFolder::Create => chooser.create_path = path,
                        ChooserFolder::CloneSource => chooser.clone_source = path,
                        ChooserFolder::CloneDestination => chooser.clone_path = path,
                    }
                    chooser.error.clear();
                } else {
                    chooser.error =
                        "No folder selected; the folder dialog was cancelled or failed.".to_owned();
                }
                context.request_repaint();
            }
            Some(Err(TryRecvError::Disconnected)) => {
                chooser.folder_receiver = None;
                chooser.error = "Folder dialog stopped unexpectedly.".to_owned();
                context.request_repaint();
            }
            Some(Err(TryRecvError::Empty)) => {
                context.request_repaint_after(Duration::from_millis(100));
            }
            None => {}
        }
        let completed = match chooser.open_receiver.as_ref().map(Receiver::try_recv) {
            Some(Ok(result)) => {
                chooser.open_receiver = None;
                chooser.clone_cancellation = None;
                Some(result)
            }
            Some(Err(TryRecvError::Disconnected)) => {
                chooser.open_receiver = None;
                chooser.clone_cancellation = None;
                chooser.error = "Repository chooser worker stopped unexpectedly.".to_owned();
                None
            }
            Some(Err(TryRecvError::Empty)) => {
                context.request_repaint_after(Duration::from_millis(100));
                None
            }
            None => None,
        };
        if let Some(results) = completed {
            self.apply_chosen_repositories(results);
        }
        if self.chooser.is_none() {
            return;
        }

        let chooser = self.chooser.as_mut().expect("chooser remains open");
        let mut open = true;
        let mut operation = None;
        let mut browse = None;
        let busy = chooser.open_receiver.is_some() || chooser.folder_receiver.is_some();
        egui::Window::new("Choose repositories")
            .open(&mut open)
            .default_width(650.0)
            .show(context, |ui| {
                ui.add_enabled_ui(!busy, |ui| {
                    ui.label("Select recent repositories to open in separate tabs.");
                    if chooser.recent_receiver.is_some() {
                        ui.spinner();
                    }
                    egui::ScrollArea::vertical()
                        .max_height(280.0)
                        .show(ui, |ui| {
                            for (index, path) in chooser.recent.iter().enumerate() {
                                let response = ui.checkbox(&mut chooser.selected[index], path);
                                if response.double_clicked() && !busy {
                                    operation =
                                        Some(ChooserOperation::Open(vec![PathBuf::from(path)]));
                                }
                            }
                        });
                    ui.horizontal(|ui| {
                        if ui
                            .add_enabled(
                                !busy && chooser.selected.iter().any(|selected| *selected),
                                egui::Button::new("Open Selected"),
                            )
                            .clicked()
                        {
                            operation = Some(ChooserOperation::Open(
                                chooser
                                    .recent
                                    .iter()
                                    .zip(&chooser.selected)
                                    .filter(|(_, selected)| **selected)
                                    .map(|(path, _)| PathBuf::from(path))
                                    .collect(),
                            ));
                        }
                    });
                    ui.separator();
                    ui.label("Or enter an existing repository path:");
                    ui.horizontal(|ui| {
                        let input = ui.text_edit_singleline(&mut chooser.path);
                        if ui
                            .add_enabled(!busy, egui::Button::new("Browse..."))
                            .clicked()
                        {
                            browse = Some((ChooserFolder::Open, chooser.path.clone()));
                        }
                        if ui
                            .add_enabled(
                                !busy && !chooser.path.trim().is_empty(),
                                egui::Button::new("Open"),
                            )
                            .clicked()
                            || (!busy
                                && !chooser.path.trim().is_empty()
                                && input.lost_focus()
                                && ui.input(|input| input.key_pressed(egui::Key::Enter)))
                        {
                            operation = Some(ChooserOperation::Open(vec![PathBuf::from(
                                chooser.path.trim(),
                            )]));
                        }
                    });
                    ui.separator();
                    ui.collapsing("Create New Repository", |ui| {
                        ui.label("Absolute directory path:");
                        ui.horizontal(|ui| {
                            ui.text_edit_singleline(&mut chooser.create_path);
                            if ui
                                .add_enabled(!busy, egui::Button::new("Browse..."))
                                .clicked()
                            {
                                browse = Some((ChooserFolder::Create, chooser.create_path.clone()));
                            }
                            if ui
                                .add_enabled(
                                    !busy && !chooser.create_path.trim().is_empty(),
                                    egui::Button::new("Create"),
                                )
                                .clicked()
                            {
                                operation = Some(ChooserOperation::Create(PathBuf::from(
                                    chooser.create_path.trim(),
                                )));
                            }
                        });
                    });
                    ui.collapsing("Clone Existing Repository", |ui| {
                        ui.label("Source URL or local repository:");
                        ui.horizontal(|ui| {
                            ui.text_edit_singleline(&mut chooser.clone_source);
                            if ui
                                .add_enabled(!busy, egui::Button::new("Browse..."))
                                .clicked()
                            {
                                browse = Some((
                                    ChooserFolder::CloneSource,
                                    chooser.clone_source.clone(),
                                ));
                            }
                        });
                        ui.label("Absolute destination directory:");
                        ui.horizontal(|ui| {
                            ui.text_edit_singleline(&mut chooser.clone_path);
                            if ui
                                .add_enabled(!busy, egui::Button::new("Browse..."))
                                .clicked()
                            {
                                browse = Some((
                                    ChooserFolder::CloneDestination,
                                    chooser.clone_path.clone(),
                                ));
                            }
                        });
                        ui.label("Clone type:");
                        ui.radio_value(
                            &mut chooser.clone_mode,
                            CloneMode::Standard,
                            "Standard (hardlinks for local repositories)",
                        );
                        ui.radio_value(
                            &mut chooser.clone_mode,
                            CloneMode::FullCopy,
                            "Full Copy (independent backup, slower)",
                        );
                        ui.radio_value(
                            &mut chooser.clone_mode,
                            CloneMode::Shared,
                            "Shared (local only, not a backup)",
                        );
                        if chooser.clone_mode == CloneMode::Shared {
                            ui.colored_label(
                                egui::Color32::YELLOW,
                                "Depends on source objects: deleting branches or pruning the source \
                                 can corrupt this clone. Use Full Copy for an independent backup.",
                            );
                        }
                        ui.checkbox(&mut chooser.clone_recursive, "Clone submodules recursively");
                        if ui
                            .add_enabled(
                                !busy
                                    && !chooser.clone_source.trim().is_empty()
                                    && !chooser.clone_path.trim().is_empty(),
                                egui::Button::new("Clone"),
                            )
                            .clicked()
                        {
                            let cancellation = CancellationToken::default();
                            chooser.clone_cancellation = Some(cancellation.clone());
                            operation = Some(ChooserOperation::Clone {
                                source: chooser.clone_source.trim().to_owned(),
                                path: PathBuf::from(chooser.clone_path.trim()),
                                mode: chooser.clone_mode,
                                recursive: chooser.clone_recursive,
                                cancellation,
                            });
                        }
                    });
                });
                if chooser.open_receiver.is_some() {
                    ui.spinner();
                    ui.label("Working... The chooser stays open until the operation finishes.");
                    if let Some(cancellation) = &chooser.clone_cancellation {
                        if ui
                            .add_enabled(
                                !cancellation.is_cancelled(),
                                egui::Button::new("Cancel Clone"),
                            )
                            .clicked()
                        {
                            cancellation.cancel();
                        }
                    }
                }
                if chooser.folder_receiver.is_some() {
                    ui.spinner();
                    ui.label("Choose a folder or cancel the folder dialog.");
                }
                if !chooser.error.is_empty() {
                    ui.colored_label(egui::Color32::LIGHT_RED, &chooser.error);
                }
            });
        if !open && !busy {
            self.chooser = None;
        } else if let Some((field, input)) = browse {
            let chooser = self.chooser.as_mut().expect("chooser remains open");
            chooser.error.clear();
            let (sender, receiver) = mpsc::channel();
            chooser.folder_receiver = Some(receiver);
            thread::spawn(move || {
                let mut dialog = rfd::FileDialog::new().set_title("Choose repository folder");
                let path = PathBuf::from(input);
                if path.is_dir() {
                    dialog = dialog.set_directory(path);
                } else if let Some(parent) = path.parent().filter(|parent| parent.is_dir()) {
                    dialog = dialog.set_directory(parent);
                }
                let _ = sender.send((field, dialog.pick_folder()));
            });
            context.request_repaint_after(Duration::from_millis(100));
        } else if let Some(operation) = operation {
            let chooser = self.chooser.as_mut().expect("chooser remains open");
            chooser.error.clear();
            let (sender, receiver) = mpsc::channel();
            chooser.open_receiver = Some(receiver);
            thread::spawn(move || {
                let result = run_chooser_operation(operation);
                let _ = sender.send(result);
            });
            context.request_repaint_after(Duration::from_millis(100));
        }
    }

    fn apply_chosen_repositories(&mut self, results: Vec<(PathBuf, io::Result<Repository>)>) {
        let mut first_opened = None;
        let mut errors = Vec::new();
        for (path, result) in results {
            match result {
                Ok(repository) => {
                    let index = self.add_repository(repository);
                    first_opened.get_or_insert(index);
                }
                Err(error) => errors.push(format!("{}: {error}", path.display())),
            }
        }
        if let Some(index) = first_opened {
            self.active_tab = index;
            self.open_error.clear();
            self.persist_session();
        }
        if errors.is_empty() && first_opened.is_some() {
            self.chooser = None;
        } else if let Some(chooser) = &mut self.chooser {
            chooser.error = format!("Repository operation failed:\n{}", errors.join("\n"));
        }
    }

    fn open_repository_tab(&mut self) {
        if self.open_path.trim().is_empty() {
            self.open_error = "Enter a repository path.".to_owned();
            return;
        }
        let path = PathBuf::from(self.open_path.trim());
        match self.add_repository_path(&path) {
            Ok(index) => {
                self.active_tab = index;
                self.open_path.clear();
                self.open_error.clear();
                self.persist_session();
            }
            Err(error) => {
                self.open_error = error.to_string();
            }
        }
    }

    fn open_submodule_tab(&mut self, path: &Path) {
        let result = self
            .tabs
            .get(self.active_tab)
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "No repository selected"))
            .and_then(|tab| tab.repository.open_submodule(path));
        match result {
            Ok(repository) => {
                self.active_tab = self.add_repository(repository);
                self.open_error.clear();
                self.persist_session();
            }
            Err(error) => self.open_error = error.to_string(),
        }
    }

    fn add_repository_path(&mut self, path: &Path) -> io::Result<usize> {
        let repository = Repository::open(path)?;
        Ok(self.add_repository(repository))
    }

    fn add_repository(&mut self, repository: Repository) -> usize {
        let root = repository.root().to_string_lossy().into_owned();
        remember_recent_repository(
            &mut self.recent_repositories,
            root,
            self.recent_repository_limit,
        );
        if let Some(index) = self
            .tabs
            .iter()
            .position(|tab| tab.repository.root() == repository.root())
        {
            index
        } else {
            let mut tab = RepoTab::new(repository);
            tab.set_show_untracked(self.show_untracked);
            tab.autosize_file_lists = match tab.repository.autosize_file_lists() {
                Ok(enabled) => enabled,
                Err(error) => {
                    tab.status_message = error.to_string();
                    self.autosize_file_lists
                }
            };
            tab.stage_untracked = self.stage_untracked;
            tab.prune_on_fetch = match tab.repository.prune_during_fetch() {
                Ok(prune) => prune,
                Err(error) => {
                    tab.status_message = error.to_string();
                    false
                }
            };
            tab.diff_context_lines = self.diff_context_lines;
            tab.diff_whole_file = self.diff_whole_file;
            self.tabs.push(tab);
            self.tabs.len() - 1
        }
    }

    fn close_tab(&mut self, index: usize) {
        if self.tabs.len() > 1 && index < self.tabs.len() {
            self.tabs.remove(index);
            if self.active_tab > index {
                self.active_tab -= 1;
            } else if self.active_tab >= self.tabs.len() {
                self.active_tab = self.tabs.len() - 1;
            }
            self.persist_session();
        }
    }

    fn reorder_tab(&mut self, source: usize, target: usize) {
        if source >= self.tabs.len() || target >= self.tabs.len() || source == target {
            return;
        }
        let active_root = self
            .tabs
            .get(self.active_tab)
            .map(|tab| tab.repository.root().to_path_buf());
        let tab = self.tabs.remove(source);
        self.tabs.insert(target, tab);
        if let Some(active_root) = active_root {
            self.active_tab = self
                .tabs
                .iter()
                .position(|tab| tab.repository.root() == active_root)
                .unwrap_or(0);
        }
        self.persist_session();
    }

    fn close_active_tab(&mut self) {
        self.close_tab(self.active_tab);
    }

    fn persist_session(&mut self) {
        let Some(session_file) = self.session_file.as_deref() else {
            return;
        };
        let Some(active_tab) = self.tabs.get(self.active_tab) else {
            return;
        };
        let session = SavedSession {
            version: SESSION_VERSION,
            repositories: self
                .tabs
                .iter()
                .map(|tab| tab.repository.root().to_string_lossy().into_owned())
                .collect(),
            active_repository: active_tab.repository.root().to_string_lossy().into_owned(),
            story_overrides: self
                .tabs
                .iter()
                .filter_map(|tab| {
                    tab.story_override.as_ref().map(|story_id| StoryAssignment {
                        repository: tab.repository.root().to_string_lossy().into_owned(),
                        story_id: story_id.clone(),
                    })
                })
                .collect(),
            group_by_story: self.tab_grouping == TabGrouping::Story,
            tab_grouping: Some(self.tab_grouping),
            expanded_worktrees: self
                .tabs
                .iter()
                .filter(|tab| tab.worktrees_expanded)
                .map(|tab| tab.repository.root().to_string_lossy().into_owned())
                .collect(),
            recent_repositories: self.recent_repositories.clone(),
        };
        if let Err(error) = write_session_file(session_file, &session) {
            self.open_error = format!("Could not save session: {error}");
        }
    }
}

impl eframe::App for GitGuiApp {
    fn raw_input_hook(&mut self, context: &egui::Context, raw_input: &mut egui::RawInput) {
        if let Some(automation) = &mut self.automation {
            automation.apply(context, raw_input);
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        GitGuiApp::ui(self, ui);
        if let Some(mut automation) = self.automation.take() {
            automation.publish_state(ui.ctx(), &self.automation_state());
            self.automation = Some(automation);
        }
    }
}

fn gui_font_definitions() -> io::Result<egui::FontDefinitions> {
    let mut fonts = egui::FontDefinitions::default();
    #[cfg(windows)]
    {
        let windows_dir = std::env::var_os("WINDIR")
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "WINDIR is not set"))?;
        for (family, filename, generic) in [
            ("Segoe UI", "segoeui.ttf", egui::FontFamily::Proportional),
            ("Consolas", "consola.ttf", egui::FontFamily::Monospace),
            ("Courier New", "cour.ttf", egui::FontFamily::Monospace),
            ("Arial", "arial.ttf", egui::FontFamily::Proportional),
            ("Tahoma", "tahoma.ttf", egui::FontFamily::Proportional),
            ("Verdana", "verdana.ttf", egui::FontFamily::Proportional),
            (
                "Times New Roman",
                "times.ttf",
                egui::FontFamily::Proportional,
            ),
        ] {
            let path = PathBuf::from(&windows_dir).join("Fonts").join(filename);
            let Ok(data) = fs::read(&path) else {
                continue;
            };
            let name = match family {
                "Segoe UI" => "segoe-ui",
                "Consolas" => "consolas",
                _ => family,
            }
            .to_owned();
            fonts
                .font_data
                .insert(name.clone(), egui::FontData::from_owned(data).into());
            fonts
                .families
                .entry(generic)
                .or_default()
                .insert(0, name.clone());
            fonts
                .families
                .entry(egui::FontFamily::Name(family.into()))
                .or_default()
                .insert(0, name);
        }
    }
    Ok(fonts)
}

#[derive(Debug, Eq, PartialEq)]
struct LaunchArguments {
    paths: Vec<PathBuf>,
    mode: LaunchMode,
    amend: bool,
    revision: Option<String>,
    file_path: Option<PathBuf>,
    line: Option<usize>,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum LaunchMode {
    #[default]
    Gui,
    Citool,
    Browser,
    Blame,
}

fn parse_launch_arguments(
    arguments: impl IntoIterator<Item = OsString>,
) -> Result<LaunchArguments, String> {
    let mut arguments = arguments.into_iter();
    let Some(first) = arguments.next() else {
        return Ok(LaunchArguments {
            paths: Vec::new(),
            mode: LaunchMode::Gui,
            amend: false,
            revision: None,
            file_path: None,
            line: None,
        });
    };
    if first.as_os_str() == OsStr::new("citool") {
        let mut paths = Vec::new();
        let mut amend = false;
        for argument in arguments {
            if argument.as_os_str() == OsStr::new("--amend") {
                amend = true;
            } else if argument.to_string_lossy().starts_with('-') {
                return Err(format!(
                    "Unsupported citool option '{}'.",
                    argument.to_string_lossy()
                ));
            } else {
                paths.push(PathBuf::from(argument));
            }
        }
        if paths.len() > 1 {
            return Err("citool accepts at most one repository path.".to_owned());
        }
        return Ok(LaunchArguments {
            paths,
            mode: LaunchMode::Citool,
            amend,
            revision: None,
            file_path: None,
            line: None,
        });
    }
    if first.as_os_str() == OsStr::new("browser") || first.as_os_str() == OsStr::new("blame") {
        let blame = first.as_os_str() == OsStr::new("blame");
        let mut revision = None;
        let mut file_path = None;
        let mut line = None;
        let mut option_end = false;
        for argument in arguments {
            let value = argument.to_string_lossy();
            if !option_end && value == "--" {
                option_end = true;
                continue;
            }
            if !option_end
                && blame
                && let Some(number) = value.strip_prefix("--line=")
            {
                let parsed = number.parse::<usize>().ok().filter(|line| *line > 0);
                if line.is_some() || parsed.is_none() {
                    return Err(format!("Invalid blame line option '{value}'."));
                }
                line = parsed;
                continue;
            }
            if !option_end && value.starts_with('-') {
                return Err(format!(
                    "Unsupported {} option '{}'.",
                    if blame { "blame" } else { "browser" },
                    value
                ));
            }
            if file_path.is_some() {
                return Err(format!(
                    "{} accepts [revision] [path].",
                    if blame { "blame" } else { "browser" }
                ));
            }
            if revision.is_none() {
                revision = Some(value.into_owned());
            } else {
                file_path = Some(PathBuf::from(argument));
            }
        }
        if blame && revision.is_none() && file_path.is_none() {
            return Err("blame requires a file path.".to_owned());
        }
        if file_path.is_none() {
            file_path = revision.take().map(PathBuf::from);
        } else {
            let Some(path) = file_path.take() else {
                unreachable!()
            };
            file_path = Some(path);
        }
        return Ok(LaunchArguments {
            paths: Vec::new(),
            mode: if blame {
                LaunchMode::Blame
            } else {
                LaunchMode::Browser
            },
            amend: false,
            revision,
            file_path,
            line,
        });
    }

    Ok(LaunchArguments {
        paths: std::iter::once(first)
            .chain(arguments)
            .map(PathBuf::from)
            .collect(),
        mode: LaunchMode::Gui,
        amend: false,
        revision: None,
        file_path: None,
        line: None,
    })
}

fn prepare_amend_message(repository: &Repository) -> io::Result<String> {
    if repository.merge_in_progress()? {
        return Err(io::Error::other(
            "cannot amend while a merge is in progress",
        ));
    }
    let message = repository.last_commit_message()?;
    if message.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "amend requires a previous commit with a commit message",
        ));
    }
    Ok(message)
}

fn configure_citool_amend(app: &mut GitGuiApp) -> io::Result<()> {
    let Some(tab) = app.tabs.first_mut() else {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "citool --amend requires an open repository",
        ));
    };
    let message = prepare_amend_message(&tab.repository)?;
    tab.amend_author = tab.repository.last_commit_author()?;
    tab.new_commit_draft = Some(std::mem::replace(&mut tab.commit_message, message));
    tab.amend = true;
    Ok(())
}

fn configure_history_launch(
    app: &mut GitGuiApp,
    mode: LaunchMode,
    revision: Option<&str>,
    path: Option<&Path>,
    line: Option<usize>,
) -> io::Result<()> {
    let Some(tab) = app.tabs.first_mut() else {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "history view requires an open repository",
        ));
    };
    let revision = revision.unwrap_or("HEAD").to_owned();
    let files = tab.repository.tree_files(&revision)?;
    let relative_path = path
        .map(|path| {
            if path.is_absolute() {
                let root = std::fs::canonicalize(tab.repository.root())?;
                let absolute = std::fs::canonicalize(path)?;
                absolute
                    .strip_prefix(root)
                    .map(Path::to_path_buf)
                    .map_err(|_| {
                        io::Error::new(
                            io::ErrorKind::InvalidInput,
                            "the requested path is outside the repository",
                        )
                    })
            } else {
                let cwd = std::env::current_dir()?;
                let root = std::fs::canonicalize(tab.repository.root())?;
                let prefix = cwd
                    .strip_prefix(&root)
                    .unwrap_or(Path::new(""))
                    .to_path_buf();
                Ok(prefix.join(path))
            }
        })
        .transpose()?;
    let preview = if let Some(path) = &relative_path {
        let file = files
            .iter()
            .find(|file| file.path == *path)
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::NotFound,
                    format!(
                        "'{}' does not exist at revision '{revision}'",
                        path.display()
                    ),
                )
            })?;
        if mode == LaunchMode::Blame {
            Some((
                path.clone(),
                FilePreview::Blame(tab.repository.blame_file(&file.commit_id, &file.path)?),
            ))
        } else {
            let contents = tab.repository.blob_contents(&file.object_id)?;
            let text = String::from_utf8(contents).map_err(|_| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("'{}' is not UTF-8 text", path.display()),
                )
            })?;
            Some((path.clone(), FilePreview::Contents(text)))
        }
    } else if mode == LaunchMode::Blame {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "blame requires a file path",
        ));
    } else {
        None
    };
    tab.file_browser = Some(FileBrowser {
        source: FileBrowserSource::Committed,
        revision,
        filter: relative_path
            .as_deref()
            .map(Path::to_string_lossy)
            .unwrap_or_default()
            .into_owned(),
        files: Some(files),
        working_files: None,
        preview,
        blame_history: Vec::new(),
        blame_scroll_to: line,
    });
    Ok(())
}

#[cfg(test)]
fn configure_gui_style(context: &egui::Context) {
    configure_gui_style_with_fonts(
        context,
        &ConfiguredFont::ui_default(),
        &ConfiguredFont::diff_default(),
    );
}

fn configure_gui_style_with_fonts(
    context: &egui::Context,
    ui_font: &ConfiguredFont,
    diff_font: &ConfiguredFont,
) {
    context.set_theme(egui::Theme::Light);
    let mut visuals = egui::Visuals::light();
    visuals.window_fill = egui::Color32::from_rgb(240, 240, 240);
    visuals.panel_fill = egui::Color32::from_rgb(240, 240, 240);
    visuals.extreme_bg_color = egui::Color32::WHITE;
    visuals.selection.bg_fill = egui::Color32::from_rgb(195, 220, 245);
    visuals.selection.stroke.color = egui::Color32::BLACK;
    visuals.menu_corner_radius = egui::CornerRadius::ZERO;
    let widgets = &mut visuals.widgets;
    for widget in [
        &mut widgets.noninteractive,
        &mut widgets.inactive,
        &mut widgets.hovered,
        &mut widgets.active,
        &mut widgets.open,
    ] {
        widget.corner_radius = egui::CornerRadius::same(1);
    }
    widgets.inactive.weak_bg_fill = egui::Color32::from_gray(225);
    widgets.inactive.bg_fill = egui::Color32::WHITE;
    widgets.inactive.bg_stroke = egui::Stroke::new(1.0, egui::Color32::from_gray(173));
    widgets.hovered.weak_bg_fill = egui::Color32::from_rgb(229, 241, 251);
    widgets.hovered.bg_fill = widgets.hovered.weak_bg_fill;
    widgets.hovered.bg_stroke = egui::Stroke::new(1.0, egui::Color32::from_rgb(0, 120, 215));
    widgets.hovered.fg_stroke = egui::Stroke::new(1.0, egui::Color32::BLACK);
    widgets.active.weak_bg_fill = egui::Color32::from_rgb(204, 228, 247);
    widgets.active.bg_fill = widgets.active.weak_bg_fill;
    widgets.active.bg_stroke = egui::Stroke::new(1.0, egui::Color32::from_rgb(0, 84, 153));
    widgets.active.fg_stroke = egui::Stroke::new(1.0, egui::Color32::BLACK);
    widgets.open = widgets.hovered;
    context.set_visuals(visuals);
    context.style_mut_of(egui::Theme::Light, |style| {
        for (text_style, size, family) in [
            (
                egui::TextStyle::Body,
                f32::from(ui_font.size),
                ui_font.egui_family(false),
            ),
            (
                egui::TextStyle::Button,
                f32::from(ui_font.size),
                ui_font.egui_family(false),
            ),
            (
                egui::TextStyle::Heading,
                (f32::from(ui_font.size) * 1.33).round(),
                ui_font.egui_family(false),
            ),
            (
                egui::TextStyle::Small,
                (f32::from(ui_font.size) * 0.83).round(),
                ui_font.egui_family(false),
            ),
            (
                egui::TextStyle::Monospace,
                f32::from(diff_font.size),
                diff_font.egui_family(true),
            ),
        ] {
            style
                .text_styles
                .insert(text_style, egui::FontId::new(size, family));
        }
        style.spacing.item_spacing = egui::vec2(5.0, 3.0);
        style.spacing.button_padding = egui::vec2(7.0, 3.0);
        style.spacing.interact_size.y = 23.0;
    });
}

fn main() {
    let mut launch_arguments = match parse_launch_arguments(std::env::args_os().skip(1)) {
        Ok(arguments) => arguments,
        Err(error) => {
            show_startup_error(&error);
            std::process::exit(2);
        }
    };
    let fallback_path = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    if matches!(
        launch_arguments.mode,
        LaunchMode::Citool | LaunchMode::Browser | LaunchMode::Blame
    ) && launch_arguments.paths.is_empty()
    {
        launch_arguments.paths.push(fallback_path.clone());
    }
    let citool = launch_arguments.mode == LaunchMode::Citool;
    let citool_result = citool.then(|| Arc::new(AtomicBool::new(false)));
    let paths = launch_arguments.paths;
    let options = if paths.is_empty() {
        read_global_options().map_err(|error| error.to_string())
    } else {
        Ok(GlobalOptions::default())
    };
    let (startup_ui_font, startup_diff_font) = if paths.is_empty() {
        (
            options
                .as_ref()
                .map(|options| options.ui_font.clone())
                .unwrap_or_else(|_| ConfiguredFont::ui_default()),
            options
                .as_ref()
                .map(|options| options.diff_font.clone())
                .unwrap_or_else(|_| ConfiguredFont::diff_default()),
        )
    } else {
        match (
            read_global_font("gui.fontui", ConfiguredFont::ui_default()),
            read_global_font("gui.fontdiff", ConfiguredFont::diff_default()),
        ) {
            (Ok(ui_font), Ok(diff_font)) => (ui_font, diff_font),
            (Err(error), _) | (_, Err(error)) => {
                show_startup_error(&error.to_string());
                std::process::exit(1);
            }
        }
    };
    // citool is a one-shot commit window; it must not replace the saved tab session.
    let session_file = if launch_arguments.mode == LaunchMode::Gui {
        default_session_file()
    } else {
        None
    };
    let mut app = match GitGuiApp::from_startup_paths(paths, fallback_path, session_file, options) {
        Ok(app) => app,
        Err(error) => {
            show_startup_error(&error.to_string());
            std::process::exit(1);
        }
    };
    if citool && app.tabs.is_empty() {
        show_startup_error(&app.open_error);
        std::process::exit(1);
    }
    if launch_arguments.amend
        && let Err(error) = configure_citool_amend(&mut app)
    {
        show_startup_error(&format!("Could not prepare citool amend: {error}"));
        std::process::exit(1);
    }
    if matches!(
        launch_arguments.mode,
        LaunchMode::Browser | LaunchMode::Blame
    ) && let Err(error) = configure_history_launch(
        &mut app,
        launch_arguments.mode,
        launch_arguments.revision.as_deref(),
        launch_arguments.file_path.as_deref(),
        launch_arguments.line,
    ) {
        show_startup_error(&format!(
            "Could not open {}: {error}",
            if launch_arguments.mode == LaunchMode::Blame {
                "blame"
            } else {
                "browser"
            }
        ));
        std::process::exit(1);
    }
    app.citool_mode = citool;
    app.citool_result = citool_result.clone();
    let fonts = match gui_font_definitions() {
        Ok(fonts) => fonts,
        Err(error) => {
            show_startup_error(&format!("Could not load UI fonts: {error}"));
            std::process::exit(1);
        }
    };

    let native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1440.0, 900.0])
            .with_min_inner_size([800.0, 600.0])
            // Automated runs must not take focus from the desktop session.
            .with_active(!egui_automation::requested()),
        ..Default::default()
    };
    let result = eframe::run_native(
        "Git GUI Rust - egui",
        native_options,
        Box::new(move |creation| {
            creation.egui_ctx.set_fonts(fonts);
            configure_gui_style_with_fonts(
                &creation.egui_ctx,
                &startup_ui_font,
                &startup_diff_font,
            );
            let mut app = app;
            app.automation = egui_automation::Automation::from_env(&creation.egui_ctx)?;
            Ok(Box::new(app))
        }),
    );
    if let Err(error) = result {
        show_startup_error(&error.to_string());
        std::process::exit(1);
    }
    if citool_result.is_some_and(|result| !result.load(Ordering::Acquire)) {
        std::process::exit(1);
    }
}

/// The GUI subsystem has no console, so startup errors need a message box on Windows.
#[cfg(windows)]
fn show_startup_error(message: &str) {
    #[link(name = "user32")]
    unsafe extern "system" {
        fn MessageBoxW(
            window: *mut std::ffi::c_void,
            text: *const u16,
            caption: *const u16,
            kind: u32,
        ) -> i32;
    }
    const MB_ICONERROR: u32 = 0x0010;
    let text: Vec<u16> = message.encode_utf16().chain(Some(0)).collect();
    let caption: Vec<u16> = "Git GUI Rust - egui"
        .encode_utf16()
        .chain(Some(0))
        .collect();
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            text.as_ptr(),
            caption.as_ptr(),
            MB_ICONERROR,
        )
    };
}

#[cfg(not(windows))]
fn show_startup_error(message: &str) {
    eprintln!("{message}");
}

fn group_story_tabs(story_ids: &[Option<String>]) -> Vec<(Option<String>, Vec<usize>)> {
    let mut groups: Vec<(Option<String>, Vec<usize>)> = Vec::new();
    let mut unassigned = Vec::new();
    for (index, story_id) in story_ids.iter().enumerate() {
        if let Some(story_id) = story_id {
            if let Some((_, indices)) = groups
                .iter_mut()
                .find(|(group_story, _)| group_story.as_ref() == Some(story_id))
            {
                indices.push(index);
            } else {
                groups.push((Some(story_id.clone()), vec![index]));
            }
        } else {
            unassigned.push(index);
        }
    }
    groups.extend(unassigned.into_iter().map(|index| (None, vec![index])));
    groups
}

fn diff_hunk_count(diff: &str) -> usize {
    diff.lines().filter(|line| line.starts_with("@@ ")).count()
}

fn diff_scroll_offset(row: usize, row_pitch: f32, viewport_height: f32) -> f32 {
    (row as f32 * row_pitch - (viewport_height - row_pitch) / 2.0).max(0.0)
}

fn hunk_for_change(rows: &[DiffDisplayLine<'_>], change_index: usize) -> usize {
    rows.iter()
        .find(|row| row.change_index == Some(change_index))
        .and_then(|row| row.hunk_index)
        .unwrap_or(0)
}

fn first_change_in_hunk(rows: &[DiffDisplayLine<'_>], hunk_index: usize) -> Option<usize> {
    rows.iter()
        .filter(|row| row.hunk_index == Some(hunk_index))
        .find_map(|row| row.change_index)
}

fn selected_hunk_rows<'a>(
    rows: &[DiffDisplayLine<'a>],
    hunk_index: usize,
) -> Vec<DiffDisplayLine<'a>> {
    rows.iter()
        .filter(|row| row.hunk_index.is_none_or(|index| index == hunk_index))
        .copied()
        .collect()
}

fn file_path_text(root: &Path, path: &Path, unix: bool) -> String {
    let text = root.join(path).to_string_lossy().into_owned();
    #[cfg(windows)]
    {
        if unix {
            text.replace('\\', "/")
        } else {
            text.replace('/', "\\")
        }
    }
    #[cfg(not(windows))]
    {
        let _ = unix;
        text
    }
}

enum FileHeaderAction {
    OpenLocal(PathBuf),
    OpenAdo(String),
}

fn url_encode_query_component(value: &str) -> String {
    let mut encoded = String::with_capacity(value.len());
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'~' | b'-') {
            encoded.push(char::from(byte));
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    encoded
}

fn ado_file_web_url(
    base_url: &str,
    head_label: &str,
    head_commit_id: Option<&str>,
    path: &Path,
) -> Option<String> {
    if base_url.is_empty() || head_label.is_empty() {
        return None;
    }
    let version = if head_label.starts_with("HEAD (") {
        format!("GC{}", head_commit_id?)
    } else {
        format!("GB{head_label}")
    };
    let unix_rel = path.to_string_lossy().replace('\\', "/");
    let full_rel = format!("/{}", unix_rel.trim_start_matches('/'));
    Some(format!(
        "{base_url}?path={}&version={}&_a=contents",
        url_encode_query_component(&full_rel),
        url_encode_query_component(&version)
    ))
}

fn open_local_file_path(path: &Path) -> io::Result<()> {
    #[cfg(windows)]
    background_command("explorer").arg(path).spawn()?;
    #[cfg(target_os = "macos")]
    background_command("open").arg(path).spawn()?;
    #[cfg(all(not(windows), not(target_os = "macos")))]
    background_command("xdg-open").arg(path).spawn()?;
    Ok(())
}

#[cfg(test)]
fn file_path_header(ui: &mut egui::Ui, root: &Path, path: &Path) -> egui::Response {
    let mut action = None;
    file_path_header_response(ui, root, path, None, &mut action)
}

fn file_path_header_with_actions(
    ui: &mut egui::Ui,
    root: &Path,
    path: &Path,
    ado_file_url: Option<&str>,
) -> Option<FileHeaderAction> {
    let mut action = None;
    file_path_header_response(ui, root, path, ado_file_url, &mut action);
    action
}

fn file_path_header_response(
    ui: &mut egui::Ui,
    root: &Path,
    path: &Path,
    ado_file_url: Option<&str>,
    action: &mut Option<FileHeaderAction>,
) -> egui::Response {
    let full_path = root.join(path);
    let native_path = file_path_text(root, path, false);
    let response = ui
        .add(
            egui::Label::new(
                egui::RichText::new(&native_path)
                    .color(egui::Color32::BLUE)
                    .underline(),
            )
            .truncate()
            .sense(egui::Sense::click()),
        )
        .on_hover_text(format!(
            "{native_path}\n\nClick to open file. Right-click for copy/open options. \
             Middle-click copies the path; double middle-click copies the Unix path."
        ))
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    if response.clicked() {
        *action = Some(FileHeaderAction::OpenLocal(full_path.clone()));
    } else if response.double_clicked_by(egui::PointerButton::Middle) {
        ui.ctx().copy_text(file_path_text(root, path, true));
    } else if response.clicked_by(egui::PointerButton::Middle) {
        ui.ctx().copy_text(native_path.clone());
    }
    response.context_menu(|ui| {
        if ui.button("Copy Path").clicked() {
            ui.ctx().copy_text(native_path.clone());
            ui.close();
        }
        if ui.button("Copy Unix Path").clicked() {
            ui.ctx().copy_text(file_path_text(root, path, true));
            ui.close();
        }
        if ui.button("Open").clicked() {
            *action = Some(FileHeaderAction::OpenLocal(full_path.clone()));
            ui.close();
        }
        if let Some(url) = ado_file_url {
            ui.separator();
            if ui.button("Open in Azure DevOps").clicked() {
                *action = Some(FileHeaderAction::OpenAdo(url.to_owned()));
                ui.close();
            }
            if ui.button("Copy Azure DevOps Link").clicked() {
                ui.ctx().copy_text(url.to_owned());
                ui.close();
            }
        }
    });
    response
}

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
enum FileListIcon {
    Plain,
    Modified,
    StagedModified,
    Question,
    Removed,
    Conflict,
    TypeChanged,
}

fn file_list_icon(status: &FileStatus, staged: bool) -> FileListIcon {
    if status.is_unmerged() {
        return FileListIcon::Conflict;
    }
    let code = if staged {
        status.index_status
    } else {
        status.worktree_status
    };
    match (staged, code) {
        (true, 'M') => FileListIcon::StagedModified,
        (true, 'D') => FileListIcon::Removed,
        (false, 'M') => FileListIcon::Modified,
        (false, 'D') => FileListIcon::Question,
        (_, 'T') => FileListIcon::TypeChanged,
        _ => FileListIcon::Plain,
    }
}

fn configure_scrollbar_style(ui: &mut egui::Ui) {
    // Scrollbars use the parent style; callers restore the original style inside the contents.
    let style = ui.style_mut();
    style.spacing.scroll.floating = false;
    style.spacing.scroll.foreground_color = false;
    style.spacing.scroll.bar_width = 14.0;
    style.spacing.scroll.bar_inner_margin = 1.0;
    style.spacing.scroll.bar_outer_margin = 1.0;
    style.visuals.extreme_bg_color = egui::Color32::from_gray(240);
    let widgets = &mut style.visuals.widgets;
    for (widget, shade) in [
        (&mut widgets.inactive, 205),
        (&mut widgets.hovered, 180),
        (&mut widgets.active, 150),
    ] {
        widget.bg_fill = egui::Color32::from_gray(shade);
        widget.corner_radius = egui::CornerRadius::ZERO;
    }
}

fn commit_message_editor(
    ui: &mut egui::Ui,
    message: &mut String,
    repository: &Path,
    width: u8,
    comment_prefix: &str,
) -> egui::containers::scroll_area::ScrollAreaOutput<egui::Response> {
    let font = egui::TextStyle::Monospace.resolve(ui.style());
    let color = ui.visuals().text_color();
    let comment_prefix = comment_prefix.to_owned();
    let mut layouter = |ui: &egui::Ui, text: &dyn egui::TextBuffer, _wrap_width: f32| {
        let mut job = egui::text::LayoutJob::default();
        job.wrap.max_width = f32::INFINITY;
        for segment in text.as_str().split_inclusive('\n') {
            let comment = segment.starts_with(&comment_prefix);
            job.append(
                segment,
                0.0,
                egui::TextFormat {
                    font_id: font.clone(),
                    color: if comment {
                        egui::Color32::from_gray(140)
                    } else {
                        color
                    },
                    ..Default::default()
                },
            );
        }
        ui.fonts_mut(|fonts| fonts.layout_job(job))
    };
    let editor = egui::Frame::new()
        .fill(egui::Color32::WHITE)
        .stroke(egui::Stroke::new(1.0, egui::Color32::from_gray(130)))
        .show(ui, |ui| {
            let content_style = ui.style().clone();
            configure_scrollbar_style(ui);
            egui::ScrollArea::both()
                .id_salt(("commit-message-scroll", repository))
                .scroll_bar_visibility(
                    egui::containers::scroll_area::ScrollBarVisibility::AlwaysVisible,
                )
                .auto_shrink([false, false])
                .show_viewport(ui, |ui, viewport| {
                    ui.set_style(content_style);
                    let editor_size =
                        commit_editor_content_size(ui, message, viewport.size(), width);
                    let desired_width = commit_editor_configured_width(ui, width);
                    ui.add_sized(
                        editor_size,
                        egui::TextEdit::multiline(message)
                            .font(egui::TextStyle::Monospace)
                            .desired_rows(9)
                            .desired_width(desired_width)
                            .frame(egui::Frame::new())
                            .margin(egui::Margin::symmetric(4, 3))
                            .layouter(&mut layouter)
                            .hint_text("Describe your changes"),
                    )
                })
        });
    if editor.inner.inner.has_focus() {
        ui.painter().rect_stroke(
            editor.response.rect,
            0.0,
            egui::Stroke::new(1.0, egui::Color32::from_rgb(0, 120, 215)),
            egui::StrokeKind::Inside,
        );
    }
    editor.inner
}

fn commit_editor_content_size(
    ui: &egui::Ui,
    text: &str,
    viewport_size: egui::Vec2,
    width: u8,
) -> egui::Vec2 {
    let font = egui::TextStyle::Monospace.resolve(ui.style());
    let color = ui.visuals().text_color();
    let longest_line = text
        .lines()
        .map(|line| {
            ui.painter()
                .layout_no_wrap(line.to_owned(), font.clone(), color)
                .size()
                .x
        })
        .fold(0.0, f32::max);
    let minimum_height = ui.text_style_height(&egui::TextStyle::Monospace) * 9.0 + 8.0;
    let configured_width = commit_editor_configured_width(ui, width);
    egui::vec2(
        viewport_size
            .x
            .max((configured_width + 12.0).min(viewport_size.x))
            .max(longest_line + 12.0),
        viewport_size.y.max(minimum_height),
    )
}

fn commit_editor_configured_width(ui: &egui::Ui, width: u8) -> f32 {
    if width == 0 {
        0.0
    } else {
        let font = egui::TextStyle::Monospace.resolve(ui.style());
        let color = ui.visuals().text_color();
        ui.painter()
            .layout_no_wrap("0".repeat(usize::from(width)), font.clone(), color)
            .size()
            .x
    }
}

fn inactive_selection_color(active: egui::Color32) -> egui::Color32 {
    let gray = ((u16::from(active.r()) + u16::from(active.g()) + u16::from(active.b())) / 3) as u8;
    egui::Color32::from_rgb(gray, gray, gray)
}

const FILE_ICON_MASK: [u8; 30] = [
    0xfe, 0x1f, 0xfe, 0x1f, 0xfe, 0x1f, 0xfe, 0x1f, 0xfe, 0x1f, 0xfe, 0x1f, 0xfe, 0x1f, 0xfe, 0x1f,
    0xfe, 0x1f, 0xfe, 0x1f, 0xfe, 0x1f, 0xfe, 0x1f, 0xfe, 0x1f, 0xfe, 0x1f, 0xfe, 0x1f,
];

fn file_icon_bitmap(icon: FileListIcon) -> ([u8; 30], egui::Color32) {
    let (bits, color) = match icon {
        FileListIcon::Plain => (
            [
                0xfe, 0x01, 0x02, 0x03, 0x02, 0x05, 0x02, 0x09, 0x02, 0x1f, 0x02, 0x10, 0x02, 0x10,
                0x02, 0x10, 0x02, 0x10, 0x02, 0x10, 0x02, 0x10, 0x02, 0x10, 0x02, 0x10, 0x02, 0x10,
                0xfe, 0x1f,
            ],
            egui::Color32::BLACK,
        ),
        FileListIcon::Modified => (
            [
                0xfe, 0x01, 0x02, 0x03, 0x7a, 0x05, 0x02, 0x09, 0x7a, 0x1f, 0x02, 0x10, 0xfa, 0x17,
                0x02, 0x10, 0xfa, 0x17, 0x02, 0x10, 0xfa, 0x17, 0x02, 0x10, 0xfa, 0x17, 0x02, 0x10,
                0xfe, 0x1f,
            ],
            egui::Color32::BLUE,
        ),
        FileListIcon::StagedModified => (
            [
                0xfe, 0x01, 0x02, 0x1a, 0x02, 0x0c, 0x02, 0x0c, 0x02, 0x16, 0x02, 0x16, 0x02, 0x13,
                0x00, 0x13, 0x86, 0x11, 0x8c, 0x11, 0xd8, 0x10, 0xf2, 0x10, 0x62, 0x10, 0x02, 0x10,
                0xfe, 0x1f,
            ],
            egui::Color32::from_rgb(0, 112, 0),
        ),
        FileListIcon::Question => (
            [
                0xfe, 0x01, 0x02, 0x02, 0xe2, 0x04, 0xf2, 0x09, 0x1a, 0x1b, 0x0a, 0x13, 0x82, 0x11,
                0xc2, 0x10, 0x62, 0x10, 0x62, 0x10, 0x02, 0x10, 0x62, 0x10, 0x62, 0x10, 0x02, 0x10,
                0xfe, 0x1f,
            ],
            egui::Color32::BLACK,
        ),
        FileListIcon::Removed => (
            [
                0xfe, 0x01, 0x02, 0x03, 0x02, 0x05, 0x02, 0x09, 0x02, 0x1f, 0x02, 0x10, 0x1a, 0x16,
                0x32, 0x13, 0xe2, 0x11, 0xc2, 0x10, 0xe2, 0x11, 0x32, 0x13, 0x1a, 0x16, 0x02, 0x10,
                0xfe, 0x1f,
            ],
            egui::Color32::RED,
        ),
        FileListIcon::Conflict => (
            [
                0xfe, 0x01, 0x02, 0x03, 0x62, 0x05, 0x62, 0x09, 0x62, 0x1f, 0x62, 0x10, 0xfa, 0x11,
                0xf2, 0x10, 0x62, 0x10, 0x02, 0x10, 0xfa, 0x17, 0x02, 0x10, 0xfa, 0x17, 0x02, 0x10,
                0xfe, 0x1f,
            ],
            egui::Color32::BLUE,
        ),
        FileListIcon::TypeChanged => (
            [
                0xfe, 0x01, 0x02, 0x03, 0x02, 0x05, 0x02, 0x09, 0x02, 0x1f, 0x62, 0x10, 0x62, 0x10,
                0xba, 0x11, 0xba, 0x11, 0x62, 0x10, 0x62, 0x10, 0x02, 0x10, 0x02, 0x10, 0x02, 0x10,
                0xfe, 0x1f,
            ],
            egui::Color32::GREEN,
        ),
    };
    (bits, color)
}

fn file_icon_image(icon: FileListIcon) -> egui::ColorImage {
    let (bits, foreground) = file_icon_bitmap(icon);
    let pixels = (0..15)
        .flat_map(|y| {
            (0..14).map(move |x| {
                let offset = y * 2 + x / 8;
                let bit = 1 << (x % 8);
                if FILE_ICON_MASK[offset] & bit == 0 {
                    egui::Color32::TRANSPARENT
                } else if bits[offset] & bit != 0 {
                    foreground
                } else {
                    egui::Color32::WHITE
                }
            })
        })
        .collect();
    egui::ColorImage::new([14, 15], pixels)
}

fn file_icon_texture(ctx: &egui::Context, icon: FileListIcon) -> egui::TextureHandle {
    let id = egui::Id::unique(("file-list-icon", icon));
    if let Some(texture) = ctx.data(|data| data.get_temp::<egui::TextureHandle>(id)) {
        return texture;
    }
    let texture = ctx.load_texture(
        format!("file-list-icon-{icon:?}"),
        file_icon_image(icon),
        egui::TextureOptions::NEAREST,
    );
    ctx.data_mut(|data| data.insert_temp(id, texture.clone()));
    texture
}

fn draw_file_list_icon(
    ctx: &egui::Context,
    painter: &egui::Painter,
    rect: egui::Rect,
    icon: FileListIcon,
) {
    let texture = file_icon_texture(ctx, icon);
    let icon_rect = egui::Rect::from_center_size(rect.center(), egui::vec2(14.0, 15.0));
    painter.image(
        texture.id(),
        icon_rect,
        egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
        egui::Color32::WHITE,
    );
}

fn first_diff_selection(statuses: &[FileStatus]) -> Option<Selection> {
    let status = statuses
        .iter()
        .find(|status| status.is_unmerged())
        .or_else(|| {
            statuses
                .iter()
                .find(|status| status.index_status != '?' && status.worktree_status != ' ')
        })?;
    Some(Selection::File {
        path: status.path.clone(),
        staged: false,
        index_status: status.index_status,
    })
}

fn file_status_description(status: &FileStatus, staged: bool) -> String {
    let index_status = if status.index_status == ' ' {
        '_'
    } else {
        status.index_status
    };
    let worktree_status = if status.worktree_status == ' ' {
        '_'
    } else {
        status.worktree_status
    };
    let (index, worktree) = if staged {
        (index_status, '_')
    } else if status.index_status == '?' {
        ('_', 'O')
    } else {
        (index_status, worktree_status)
    };
    match (index, worktree) {
        ('_', 'M') => "Modified, not staged",
        ('M', '_') | ('A', '_') => "Staged for commit",
        ('M', 'M') | ('A', 'M') => "Portions staged for commit",
        ('M', 'D') | ('A', 'D') => "Staged for commit, missing",
        ('_', 'O') => "Untracked, not staged",
        ('_', 'D') => "Missing",
        ('D', '_') => "Staged for removal",
        ('D', 'O') => "Staged for removal, still present",
        ('_', 'T') => "File type changed, not staged",
        ('T', '_') => "File type changed, staged",
        ('M', 'T') | ('A', 'T') => "File type changed, old type staged for commit",
        ('T', 'M') => "File type change staged, modification not staged",
        ('T', 'D') => "File type change staged, file missing",
        (_, 'U') | ('U', _) | ('A', 'A') | ('D', 'D') => "Requires merge resolution",
        _ => "Changed",
    }
    .to_owned()
}

#[derive(Debug, PartialEq)]
struct FileListSplit {
    default_height: f32,
    min_height: f32,
    max_height: f32,
}

fn file_list_split(
    available_height: f32,
    unstaged_count: usize,
    staged_count: usize,
    row_height: f32,
    header_height: f32,
) -> FileListSplit {
    let available_height = available_height.max(1.0);
    let min_rows = 3.0;
    let min_share = available_height * 0.2;
    let max_share = available_height * 0.8;
    let unstaged_min = (header_height + min_rows * row_height).min(max_share);
    let staged_min = (header_height + min_rows * row_height).min(max_share);
    let min_height = unstaged_min.max(min_share);
    let max_height = (available_height - staged_min).min(max_share);
    let (min_height, max_height) = if min_height <= max_height {
        (min_height, max_height)
    } else {
        (available_height * 0.5, available_height * 0.5)
    };
    let unstaged_wanted = header_height + unstaged_count.max(3) as f32 * row_height;
    let staged_wanted = header_height + staged_count.max(3) as f32 * row_height;
    let default_height = (available_height * unstaged_wanted / (unstaged_wanted + staged_wanted))
        .clamp(min_height, max_height);
    FileListSplit {
        default_height,
        min_height,
        max_height,
    }
}

#[derive(Debug, PartialEq)]
struct FileColumnSize {
    default_width: f32,
    min_width: f32,
    max_width: f32,
}

fn file_column_size(available_width: f32, content_width: f32) -> FileColumnSize {
    let available_width = available_width.max(1.0);
    let max_width = (available_width * 0.4).max(1.0);
    let min_width = 300.0_f32.max(available_width * 0.2).min(max_width);
    let default_width = (content_width + 32.0).clamp(min_width, max_width);
    FileColumnSize {
        default_width,
        min_width,
        max_width,
    }
}

fn story_id_from_branch(branch: &str) -> Option<String> {
    let (kind, remainder) = branch.split_once('/')?;
    if !matches!(kind, "t" | "story" | "bug" | "task") {
        return None;
    }
    let digit_count = remainder
        .bytes()
        .take_while(|byte| byte.is_ascii_digit())
        .count();
    if digit_count == 0 || remainder.starts_with('0') {
        return None;
    }
    let suffix = &remainder[digit_count..];
    if suffix
        .chars()
        .next()
        .is_some_and(|character| !matches!(character, '-' | '_' | '/'))
    {
        return None;
    }
    Some(remainder[..digit_count].to_owned())
}

fn find_diff_matches(rows: &[DiffDisplayLine<'_>], query: &str) -> Vec<usize> {
    let query = query.to_lowercase();
    if query.is_empty() {
        return Vec::new();
    }
    rows.iter()
        .enumerate()
        .filter_map(|(index, row)| row.text.to_lowercase().contains(&query).then_some(index))
        .collect()
}

fn diff_change_lines<'a>(rows: &[DiffDisplayLine<'a>]) -> Vec<&'a str> {
    rows.iter()
        .filter(|row| row.change_index.is_some())
        .map(|row| row.text)
        .collect()
}

fn diff_map_markers(rows: &[DiffDisplayLine<'_>]) -> Vec<DiffMapMarker> {
    rows.iter()
        .filter_map(|row| {
            Some(DiffMapMarker {
                change_index: row.change_index?,
                hunk_index: row.hunk_index?,
                line: row.new_line.or(row.old_line)?,
                kind: row.kind,
            })
        })
        .collect()
}

fn nearest_diff_map_marker(markers: &[DiffMapMarker], position: f32) -> Option<DiffMapMarker> {
    let max_line = markers.iter().map(|marker| marker.line).max()?;
    let target_line = position.clamp(0.0, 1.0) * max_line.saturating_sub(1) as f32 + 1.0;
    markers
        .iter()
        .min_by(|left, right| {
            (left.line as f32 - target_line)
                .abs()
                .total_cmp(&(right.line as f32 - target_line).abs())
        })
        .copied()
}

fn draw_diff_change_map(
    ui: &mut egui::Ui,
    markers: &[DiffMapMarker],
    selected_hunk: usize,
    selected_change: usize,
    height: f32,
) -> Option<DiffMapMarker> {
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(ui.available_width().min(12.0), height),
        egui::Sense::click_and_drag(),
    );
    let response = response.on_hover_text("Click a mark to jump to that changed line");
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 0.0, egui::Color32::from_rgb(240, 240, 240));
    let max_line = markers.iter().map(|marker| marker.line).max().unwrap_or(1);
    let line_span = max_line.saturating_sub(1).max(1) as f32;
    for marker in markers {
        let y =
            rect.top() + (marker.line.saturating_sub(1) as f32 / line_span) * (rect.height() - 3.0);
        let color = if marker.change_index == selected_change {
            egui::Color32::from_rgb(255, 207, 87)
        } else if marker.hunk_index == selected_hunk {
            egui::Color32::from_rgb(85, 100, 120)
        } else {
            match marker.kind {
                DiffLineKind::Addition => egui::Color32::from_rgb(0, 150, 0),
                DiffLineKind::Deletion => egui::Color32::from_rgb(210, 35, 35),
                _ => continue,
            }
        };
        let mark = egui::Rect::from_min_size(
            egui::pos2(rect.left() + 2.0, y),
            egui::vec2(rect.width() - 4.0, 3.0),
        );
        painter.rect_filled(mark, 1.0, color);
    }
    if response.clicked() || response.dragged() {
        response.interact_pointer_pos().and_then(|position| {
            nearest_diff_map_marker(markers, (position.y - rect.top()) / rect.height())
        })
    } else {
        None
    }
}

fn diff_display_lines(diff: &str) -> Vec<DiffDisplayLine<'_>> {
    let mut rows = Vec::new();
    let mut old_line = None;
    let mut new_line = None;
    let mut change_index = 0;
    let mut hunk_index = None;
    let mut hunk_total = 0;
    let mut in_combined_hunk = false;

    for line in diff.lines() {
        if line.starts_with("diff --git ") || line.starts_with("diff --cc ") {
            old_line = None;
            new_line = None;
            hunk_index = None;
            in_combined_hunk = false;
        }
        // Conflicted files show Git's combined diff, with one prefix column per parent.
        if line.starts_with("@@@ ") {
            in_combined_hunk = true;
            rows.push(DiffDisplayLine {
                old_line: None,
                new_line: None,
                change_index: None,
                hunk_index: None,
                kind: DiffLineKind::Hunk,
                text: line,
            });
            continue;
        }
        if in_combined_hunk {
            let prefix = line.get(..2).unwrap_or(line);
            let kind = if prefix.contains('+') {
                DiffLineKind::Addition
            } else if prefix.contains('-') {
                DiffLineKind::Deletion
            } else {
                DiffLineKind::Context
            };
            rows.push(DiffDisplayLine {
                old_line: None,
                new_line: None,
                change_index: None,
                hunk_index: None,
                kind,
                text: line,
            });
            continue;
        }
        if line.starts_with("@@ ") {
            (old_line, new_line) = parse_display_hunk_starts(line)
                .map(|(old, new)| (Some(old), Some(new)))
                .unwrap_or((None, None));
            hunk_index = Some(hunk_total);
            hunk_total += 1;
            rows.push(DiffDisplayLine {
                old_line: None,
                new_line: None,
                change_index: None,
                hunk_index,
                kind: DiffLineKind::Hunk,
                text: line,
            });
            continue;
        }

        let Some((old_number, new_number)) = old_line.zip(new_line) else {
            rows.push(DiffDisplayLine {
                old_line: None,
                new_line: None,
                change_index: None,
                hunk_index,
                kind: DiffLineKind::Metadata,
                text: line,
            });
            continue;
        };

        if line.starts_with('+') {
            rows.push(DiffDisplayLine {
                old_line: None,
                new_line: Some(new_number),
                change_index: Some(change_index),
                hunk_index,
                kind: DiffLineKind::Addition,
                text: line,
            });
            new_line = Some(new_number + 1);
            change_index += 1;
        } else if line.starts_with('-') {
            rows.push(DiffDisplayLine {
                old_line: Some(old_number),
                new_line: None,
                change_index: Some(change_index),
                hunk_index,
                kind: DiffLineKind::Deletion,
                text: line,
            });
            old_line = Some(old_number + 1);
            change_index += 1;
        } else if line.starts_with(' ') {
            rows.push(DiffDisplayLine {
                old_line: Some(old_number),
                new_line: Some(new_number),
                change_index: None,
                hunk_index,
                kind: DiffLineKind::Context,
                text: line,
            });
            old_line = Some(old_number + 1);
            new_line = Some(new_number + 1);
        } else {
            rows.push(DiffDisplayLine {
                old_line: None,
                new_line: None,
                change_index: None,
                hunk_index,
                kind: DiffLineKind::Metadata,
                text: line,
            });
        }
    }
    rows
}

fn parse_display_hunk_starts(line: &str) -> Option<(usize, usize)> {
    let ranges = line.strip_prefix("@@ ")?.split_once(" @@")?.0;
    let mut ranges = ranges.split_whitespace();
    let old_start = parse_display_range_start(ranges.next()?, '-')?;
    let new_start = parse_display_range_start(ranges.next()?, '+')?;
    Some((old_start, new_start))
}

fn parse_display_range_start(range: &str, sign: char) -> Option<usize> {
    let range = range.strip_prefix(sign)?;
    range
        .split_once(',')
        .map_or(range, |(start, _)| start)
        .parse()
        .ok()
}

#[cfg(test)]
mod diff_display_tests {
    use super::{
        DiffLineKind, DiffSearch, FileListIcon, Selection, append_signoff,
        commit_editor_configured_width, commit_editor_content_size, diff_change_lines,
        diff_display_lines, diff_map_markers, diff_scroll_offset, file_icon_image, file_list_icon,
        file_status_description, first_change_in_hunk, first_diff_selection, group_story_tabs,
        gui_font_definitions, hunk_for_change, inactive_selection_color, nearest_diff_map_marker,
        repository_tab_label, selected_hunk_rows, story_id_from_branch,
    };
    use eframe::egui;
    #[test]
    fn repository_tab_labels_use_short_folder_names_and_retain_branch() {
        let root = std::path::Path::new("workspace").join("platform-mapping-api");
        assert_eq!(
            repository_tab_label(&root, "t/195350-npi-mapping-not-updating"),
            "platform-mapping-api  [t/195350-npi-mapping-not-updating]"
        );
    }

    #[test]
    fn file_status_descriptions_distinguish_staged_and_unstaged_changes() {
        use git_gui_rust_core::FileStatus;
        use std::path::PathBuf;

        let status = |index_status, worktree_status| FileStatus {
            path: PathBuf::from("sample.txt"),
            index_status,
            worktree_status,
            is_submodule: false,
        };
        assert_eq!(
            file_status_description(&status(' ', 'M'), false),
            "Modified, not staged"
        );
        assert_eq!(
            file_status_description(&status('M', ' '), true),
            "Staged for commit"
        );
        assert_eq!(
            file_status_description(&status('M', 'M'), false),
            "Portions staged for commit"
        );
        assert_eq!(
            file_status_description(&status('?', ' '), false),
            "Untracked, not staged"
        );
        assert_eq!(
            file_status_description(&status('U', 'U'), false),
            "Requires merge resolution"
        );
        assert_eq!(
            file_status_description(&status('M', 'D'), false),
            "Staged for commit, missing"
        );
        assert_eq!(
            file_status_description(&status('T', ' '), true),
            "File type changed, staged"
        );
    }

    #[test]
    fn signoff_appends_after_message_and_headers_without_duplicates() {
        let trailer = "Signed-off-by: Rust Developer <rust@example.invalid>";
        assert_eq!(
            append_signoff("A change", "Rust Developer <rust@example.invalid>"),
            format!("A change\n\n{trailer}")
        );
        assert_eq!(
            append_signoff(
                "A change\n\nChange-Id: Iabc123",
                "Rust Developer <rust@example.invalid>"
            ),
            format!("A change\n\nChange-Id: Iabc123\n{trailer}")
        );
        assert_eq!(
            append_signoff(trailer, "Rust Developer <rust@example.invalid>"),
            trailer
        );
        assert_eq!(
            append_signoff("", "Rust Developer <rust@example.invalid>"),
            trailer
        );
    }

    #[test]
    fn file_list_icons_match_staged_and_unstaged_states() {
        use git_gui_rust_core::FileStatus;
        use std::path::PathBuf;
        let status = |index_status, worktree_status| FileStatus {
            path: PathBuf::from("sample.txt"),
            index_status,
            worktree_status,
            is_submodule: false,
        };
        assert_eq!(
            file_list_icon(&status('M', ' '), true),
            FileListIcon::StagedModified
        );
        assert_eq!(
            file_list_icon(&status(' ', 'M'), false),
            FileListIcon::Modified
        );
        assert_eq!(
            file_list_icon(&status('D', ' '), true),
            FileListIcon::Removed
        );
        assert_eq!(
            file_list_icon(&status(' ', 'D'), false),
            FileListIcon::Question
        );
        assert_eq!(
            file_list_icon(&status('U', 'U'), false),
            FileListIcon::Conflict
        );
        assert_eq!(
            file_list_icon(&status(' ', 'T'), false),
            FileListIcon::TypeChanged
        );
        assert_eq!(
            file_list_icon(&status('?', '?'), false),
            FileListIcon::Plain
        );
    }

    #[test]
    fn file_list_icon_bitmaps_preserve_tk_pixels_and_mask() {
        let image = file_icon_image(FileListIcon::Modified);
        assert_eq!(image.size, [14, 15]);
        assert_eq!(image.pixels[0], egui::Color32::TRANSPARENT);
        assert_eq!(image.pixels[14 + 2], egui::Color32::WHITE);
        assert_eq!(image.pixels[2 * 14 + 3], egui::Color32::BLUE);
    }

    #[test]
    fn configured_fonts_parse_tcl_quotes_and_braces() {
        let quoted = super::ConfiguredFont::parse(
            r#"-family "Courier New" -size 16 -weight normal -slant roman"#,
            super::ConfiguredFont::ui_default(),
        )
        .unwrap();
        assert_eq!(quoted.family, "Courier New");
        assert_eq!(quoted.size, 16);

        let braced = super::ConfiguredFont::parse(
            "-family {Segoe UI} -size 14 -weight normal",
            super::ConfiguredFont::diff_default(),
        )
        .unwrap();
        assert_eq!(braced.family, "Segoe UI");
        assert_eq!(braced.size, 14);
        assert!(
            braced
                .git_config_value()
                .contains(r#"-family "Segoe UI" -size 14"#)
        );
    }

    #[test]
    fn configured_fonts_reject_invalid_sizes() {
        let error = super::ConfiguredFont::parse(
            r#"-family Arial -size 100"#,
            super::ConfiguredFont::ui_default(),
        )
        .unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
    }

    #[test]
    fn configured_fonts_update_egui_text_styles() {
        let context = egui::Context::default();
        context.set_fonts(super::gui_font_definitions().unwrap());
        super::configure_gui_style_with_fonts(
            &context,
            &super::ConfiguredFont {
                family: "Segoe UI".to_owned(),
                size: 16,
            },
            &super::ConfiguredFont {
                family: "Consolas".to_owned(),
                size: 14,
            },
        );
        let style = context.style_of(egui::Theme::Light);
        assert_eq!(egui::TextStyle::Body.resolve(&style).size, 16.0);
        assert_eq!(egui::TextStyle::Monospace.resolve(&style).size, 14.0);
    }

    #[cfg(windows)]
    #[test]
    fn gui_font_definitions_register_windows_font_faces() {
        let fonts = gui_font_definitions().expect("Windows UI fonts should load");
        assert!(fonts.font_data.contains_key("segoe-ui"));
        assert!(fonts.font_data.contains_key("consolas"));
        assert!(
            fonts.families[&egui::FontFamily::Proportional]
                .iter()
                .any(|font| font == "segoe-ui")
        );
        assert!(
            fonts.families[&egui::FontFamily::Monospace]
                .iter()
                .any(|font| font == "consolas")
        );
        assert!(
            fonts.families[&egui::FontFamily::Name("Courier New".into())]
                .iter()
                .any(|font| font == "Courier New")
        );
    }

    #[test]
    fn system_font_families_include_windows_fonts() {
        let families = super::system_font_families();
        assert!(
            families
                .iter()
                .any(|family| family.eq_ignore_ascii_case("Segoe UI"))
        );
        assert!(
            families
                .iter()
                .any(|family| family.eq_ignore_ascii_case("Consolas"))
        );
        assert!(
            families
                .windows(2)
                .all(|pair| pair[0].to_ascii_lowercase() < pair[1].to_ascii_lowercase())
        );
    }

    #[test]
    fn inactive_file_selection_uses_average_grayscale() {
        assert_eq!(
            inactive_selection_color(egui::Color32::from_rgb(195, 220, 245)),
            egui::Color32::from_rgb(220, 220, 220)
        );
    }

    #[test]
    fn commit_editor_scroll_area_fits_nine_rows_and_long_lines() {
        let context = egui::Context::default();
        let mut editor_size = egui::Vec2::ZERO;
        let text = "long line ".repeat(20);
        let mut output = context.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(400.0, 100.0),
                )),
                ..Default::default()
            },
            |ui| {
                editor_size = commit_editor_content_size(ui, &text, egui::vec2(200.0, 40.0), 75);
            },
        );
        output.textures_delta.clear();
        assert!(
            editor_size.x > 200.0,
            "long commit lines must scroll horizontally"
        );
        assert!(
            editor_size.y > 40.0,
            "the editor must retain its nine-row height"
        );
    }

    #[test]
    fn configured_commit_width_changes_the_editor_desired_width() {
        let context = egui::Context::default();
        let mut sizes = (0.0, 0.0);
        let mut output = context.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1000.0, 100.0),
                )),
                ..Default::default()
            },
            |ui| {
                sizes.0 = commit_editor_configured_width(ui, 20);
                sizes.1 = commit_editor_configured_width(ui, 80);
            },
        );
        output.textures_delta.clear();
        assert!(sizes.1 > sizes.0);
    }

    #[test]
    fn commit_editor_gray_styles_lines_with_configured_comment_prefix() {
        let context = egui::Context::default();
        super::configure_gui_style(&context);
        let mut message = "Subject\n;; generated note\nBody\n".to_owned();
        let mut output: Option<egui::FullOutput> = None;
        for _ in 0..3 {
            if let Some(mut previous) = output.take() {
                previous.textures_delta.clear();
            }
            output = Some(context.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(800.0, 300.0),
                    )),
                    ..Default::default()
                },
                |ui| {
                    super::commit_message_editor(
                        ui,
                        &mut message,
                        std::path::Path::new("comment-render-test"),
                        75,
                        ";;",
                    );
                },
            ));
        }
        let mut output = output.unwrap();
        output.textures_delta.clear();
        fn gray_text(shape: &egui::Shape) -> bool {
            match shape {
                egui::Shape::Text(text) => text
                    .galley
                    .job
                    .sections
                    .iter()
                    .any(|section| section.format.color == egui::Color32::from_gray(140)),
                egui::Shape::Vec(shapes) => shapes.iter().any(gray_text),
                _ => false,
            }
        }
        assert!(output.shapes.iter().any(|shape| gray_text(&shape.shape)));
    }

    #[test]
    fn commit_editor_scrollbars_use_the_inner_viewport() {
        fn handle_color(
            shape: &egui::Shape,
            viewport: egui::Rect,
            horizontal: bool,
        ) -> Option<egui::Color32> {
            match shape {
                egui::Shape::Vec(shapes) => shapes
                    .iter()
                    .find_map(|shape| handle_color(shape, viewport, horizontal)),
                egui::Shape::Rect(rect) => {
                    let in_gutter = if horizontal {
                        rect.rect.top() >= viewport.bottom()
                            && rect.rect.height() <= 20.0
                            && rect.rect.width() > 0.0
                    } else {
                        rect.rect.left() >= viewport.right()
                            && rect.rect.width() <= 20.0
                            && rect.rect.height() > 0.0
                    };
                    (in_gutter && rect.fill.a() == 255 && rect.fill.r() < 235).then_some(rect.fill)
                }
                _ => None,
            }
        }

        for size in [egui::vec2(800.0, 300.0), egui::vec2(300.0, 240.0)] {
            for (text, horizontal_overflow, vertical_overflow) in [
                (String::new(), false, false),
                ("Short commit message".to_owned(), false, false),
                ("long line ".repeat(100), true, false),
                ("Message line\n".repeat(50), false, true),
            ] {
                let context = egui::Context::default();
                super::configure_gui_style(&context);
                let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
                let mut message = text.clone();
                for _ in 0..3 {
                    let mut viewport = egui::Rect::NOTHING;
                    let mut output = context.run_ui(
                        egui::RawInput {
                            screen_rect: Some(screen),
                            ..Default::default()
                        },
                        |ui| {
                            let editor = super::commit_message_editor(
                                ui,
                                &mut message,
                                std::path::Path::new("commit-editor-test"),
                                75,
                                "#",
                            );
                            viewport = editor.inner_rect;
                            assert!(screen.contains_rect(editor.inner_rect));
                            let overflow = editor.content_size - editor.inner_rect.size();
                            if horizontal_overflow {
                                assert!(overflow.x > 100.0, "long lines must remain unwrapped");
                            } else {
                                assert!(
                                    overflow.x.abs() < 1.0,
                                    "scrollbar space must not create horizontal overflow: {overflow:?}"
                                );
                            }
                            if vertical_overflow {
                                assert!(overflow.y > 100.0, "long messages must scroll vertically");
                            } else {
                                assert!(
                                    overflow.y.abs() < 1.0,
                                    "short messages must fit vertically: {overflow:?}"
                                );
                            }
                        },
                    );
                    output.textures_delta.clear();
                    for horizontal in [false, true] {
                        let color = output
                            .shapes
                            .iter()
                            .find_map(|shape| handle_color(&shape.shape, viewport, horizontal))
                            .expect(
                                "each scrollbar must have a visible thumb outside the viewport",
                            );
                        assert!(
                            color.r() >= 120 && color.r() == color.g() && color.g() == color.b(),
                            "scrollbar thumbs must stay light gray instead of using text colors: {color:?}"
                        );
                    }
                }
                assert_eq!(message, text);
            }
        }
    }

    #[test]
    fn initial_diff_selection_prefers_conflicts_and_skips_untracked_files() {
        use git_gui_rust_core::FileStatus;
        use std::path::PathBuf;

        let status = |path, index_status, worktree_status| FileStatus {
            path: PathBuf::from(path),
            index_status,
            worktree_status,
            is_submodule: false,
        };
        let statuses = [
            status("modified.txt", ' ', 'M'),
            status("untracked.txt", '?', ' '),
            status("conflict.txt", 'U', 'U'),
        ];
        assert!(matches!(
            first_diff_selection(&statuses),
            Some(Selection::File { path, staged: false, .. })
                if path == PathBuf::from("conflict.txt")
        ));

        let statuses = [
            status("untracked.txt", '?', ' '),
            status("modified.txt", ' ', 'M'),
        ];
        assert!(matches!(
            first_diff_selection(&statuses),
            Some(Selection::File { path, staged: false, .. })
                if path == PathBuf::from("modified.txt")
        ));

        let statuses = [
            status("untracked.txt", '?', ' '),
            status("staged.txt", 'M', ' '),
        ];
        assert!(first_diff_selection(&statuses).is_none());
    }

    #[test]
    fn file_paths_preserve_spaces_unicode_and_missing_files() {
        use std::path::Path;
        #[cfg(windows)]
        let root = Path::new("C:/work/repo with spaces");
        #[cfg(not(windows))]
        let root = Path::new("/work/repo with spaces");
        let path = Path::new("deleted folder").join("file \u{e9}.txt");
        let native = super::file_path_text(root, &path, false);
        let unix = super::file_path_text(root, &path, true);
        #[cfg(windows)]
        {
            assert_eq!(
                native,
                "C:\\work\\repo with spaces\\deleted folder\\file \u{e9}.txt"
            );
            assert_eq!(
                unix,
                "C:/work/repo with spaces/deleted folder/file \u{e9}.txt"
            );
        }
        #[cfg(not(windows))]
        {
            assert_eq!(
                native,
                "/work/repo with spaces/deleted folder/file \u{e9}.txt"
            );
            assert_eq!(unix, native);
            assert_eq!(
                super::file_path_text(root, Path::new("back\\slash.txt"), true),
                "/work/repo with spaces/back\\slash.txt"
            );
        }
    }

    #[test]
    fn middle_clicks_copy_native_then_unix_paths_from_the_header() {
        use eframe::egui;
        use std::path::Path;
        let context = egui::Context::default();
        let root = std::env::temp_dir();
        let path = Path::new("missing file.txt");
        let mut position = egui::Pos2::ZERO;
        let mut output = context.run_ui(egui::RawInput::default(), |ui| {
            position = super::file_path_header(ui, &root, path).rect.center();
        });
        output.textures_delta.clear();
        for (time, unix) in [(1.0, false), (1.1, true)] {
            let input = egui::RawInput {
                time: Some(time),
                events: vec![
                    egui::Event::PointerMoved(position),
                    egui::Event::PointerButton {
                        pos: position,
                        button: egui::PointerButton::Middle,
                        pressed: true,
                        modifiers: egui::Modifiers::NONE,
                    },
                    egui::Event::PointerButton {
                        pos: position,
                        button: egui::PointerButton::Middle,
                        pressed: false,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
                ..Default::default()
            };
            let mut output = context.run_ui(input, |ui| {
                super::file_path_header(ui, &root, path);
            });
            output.textures_delta.clear();
            let expected = super::file_path_text(&root, path, unix);
            assert!(
                output.platform_output.commands.iter().any(|command| {
                    matches!(command, egui::OutputCommand::CopyText(text) if text == &expected)
                }),
                "middle click should copy {expected:?}"
            );
        }
    }

    #[test]
    fn combined_conflict_diffs_color_both_parent_columns_without_change_indices() {
        let diff = "diff --cc a.txt\nindex 1,2..0\n--- a/a.txt\n+++ b/a.txt\n@@@ -1,3 -1,3 +1,7 @@@\n  line one\n++<<<<<<< HEAD\n +main edit\n- old\n++=======\n";
        let rows = diff_display_lines(diff);
        let kinds: Vec<DiffLineKind> = rows.iter().map(|row| row.kind).collect();
        assert_eq!(
            kinds,
            [
                DiffLineKind::Metadata,
                DiffLineKind::Metadata,
                DiffLineKind::Metadata,
                DiffLineKind::Metadata,
                DiffLineKind::Hunk,
                DiffLineKind::Context,
                DiffLineKind::Addition,
                DiffLineKind::Addition,
                DiffLineKind::Deletion,
                DiffLineKind::Addition,
            ]
        );
        assert!(rows.iter().all(|row| row.change_index.is_none()));
    }

    #[test]
    fn diff_change_map_covers_all_hunks_and_selects_nearby_file_lines() {
        let diff = "diff --git a/file.txt b/file.txt\n--- a/file.txt\n+++ b/file.txt\n@@ -10 +10 @@\n-old first\n+new first\n@@ -90 +90 @@\n-old last\n+new last\n";
        let rows = diff_display_lines(diff);
        let markers = diff_map_markers(&rows);

        assert_eq!(markers.len(), 4);
        assert_eq!(markers[0].kind, DiffLineKind::Deletion);
        assert_eq!(markers[1].kind, DiffLineKind::Addition);
        assert_eq!(markers[0].line, 10);
        assert_eq!(markers[2].line, 90);

        let selected = nearest_diff_map_marker(&markers, 0.95).unwrap();
        assert_eq!(selected.hunk_index, 1);
        assert_eq!(selected.change_index, 2);
        assert!(nearest_diff_map_marker(&[], 0.5).is_none());
    }

    #[test]
    fn diff_scrolling_centers_the_target_row_once() {
        assert_eq!(diff_scroll_offset(0, 24.0, 240.0), 0.0);
        assert_eq!(diff_scroll_offset(100, 24.0, 240.0), 2400.0 - 108.0);

        let diff = "@@ -1,2 +1,2 @@\n-Needle\n+needle\n";
        let rows = diff_display_lines(diff);
        let mut search = DiffSearch {
            query: "needle".to_owned(),
            ..DiffSearch::default()
        };
        search.update(&rows, 1, 0);
        assert!(std::mem::take(&mut search.scroll_pending));
        search.update(&rows, 1, 0);
        assert!(!search.scroll_pending);
        search.next();
        assert!(search.scroll_pending);
    }

    #[test]
    fn colors_and_numbers_changed_lines_without_mistaking_patch_headers_for_content() {
        let diff = "diff --git a/file.txt b/file.txt\n--- a/file.txt\n+++ b/file.txt\n@@ -1,3 +1,4 @@\n line 1\n-line 2\n+new line\n+++literal plus\n line 3\n";
        let rows = diff_display_lines(diff);
        let content: Vec<_> = rows
            .iter()
            .filter(|row| row.change_index.is_some() || row.kind == DiffLineKind::Context)
            .collect();

        assert_eq!(content[0].old_line, Some(1));
        assert_eq!(content[0].new_line, Some(1));
        assert_eq!(content[1].old_line, Some(2));
        assert_eq!(content[1].kind, DiffLineKind::Deletion);
        assert_eq!(content[2].new_line, Some(2));
        assert_eq!(content[2].kind, DiffLineKind::Addition);
        assert_eq!(content[3].new_line, Some(3));
        assert_eq!(content[3].text, "+++literal plus");
        assert_eq!(content[4].old_line, Some(3));
        assert_eq!(content[4].new_line, Some(4));
        assert_eq!(
            diff_change_lines(&rows),
            ["-line 2", "+new line", "+++literal plus"]
        );
    }

    #[test]
    fn diff_search_is_case_insensitive_and_navigation_wraps() {
        let diff = "diff --git a/file.txt b/file.txt\n--- a/file.txt\n+++ b/file.txt\n@@ -1,2 +1,2 @@\n-Needle old\n+needle new\n";
        let rows = diff_display_lines(diff);
        let mut search = DiffSearch {
            query: "NEEDLE".to_owned(),
            ..Default::default()
        };
        search.update(&rows, 1, 0);

        assert_eq!(search.match_rows.len(), 2);
        assert_eq!(search.active_row(), Some(search.match_rows[0]));
        search.next();
        assert_eq!(search.active_row(), Some(search.match_rows[1]));
        search.next();
        assert_eq!(search.active_row(), Some(search.match_rows[0]));
        search.previous();
        assert_eq!(search.active_row(), Some(search.match_rows[1]));

        search.query = "missing".to_owned();
        search.update(&rows, 1, 0);
        assert!(search.match_rows.is_empty());
        assert_eq!(search.active_row(), None);
        search.next();
        search.previous();
        assert_eq!(search.active_row(), None);
    }

    #[test]
    fn changed_line_navigation_tracks_its_hunk_across_the_whole_file() {
        let diff = "diff --git a/file.txt b/file.txt\n--- a/file.txt\n+++ b/file.txt\n@@ -1 +1 @@\n-first\n+first changed\n@@ -20 +20 @@\n-second\n+second changed\n";

        let rows = diff_display_lines(diff);

        assert_eq!(hunk_for_change(&rows, 0), 0);
        assert_eq!(hunk_for_change(&rows, 1), 0);
        assert_eq!(hunk_for_change(&rows, 2), 1);
        assert_eq!(hunk_for_change(&rows, 3), 1);
        assert_eq!(first_change_in_hunk(&rows, 0), Some(0));
        assert_eq!(first_change_in_hunk(&rows, 1), Some(2));
        assert_eq!(first_change_in_hunk(&rows, 2), None);

        let second_hunk = selected_hunk_rows(&rows, hunk_for_change(&rows, 2));
        let texts: Vec<_> = second_hunk.iter().map(|row| row.text).collect();
        assert!(texts.contains(&"-second"));
        assert!(!texts.contains(&"-first"));
        assert!(texts.contains(&"+++ b/file.txt"));
        let highlighted: Vec<_> = second_hunk
            .iter()
            .filter(|row| row.change_index == Some(2))
            .map(|row| row.text)
            .collect();
        assert_eq!(highlighted, ["-second"]);
    }

    #[test]
    fn story_ids_follow_supported_branch_prefixes_and_positive_delimited_numbers() {
        for (branch, expected) in [
            ("t/191750-fix", Some("191750")),
            ("story/192583", Some("192583")),
            ("bug/12_fix", Some("12")),
            ("task/34/subtask", Some("34")),
            ("main", None),
            ("release/2026-11", None),
            ("feature/191750", None),
            ("t/191750suffix", None),
            ("t/0191750-fix", None),
            ("t/0", None),
        ] {
            assert_eq!(
                story_id_from_branch(branch).as_deref(),
                expected,
                "{branch}"
            );
        }
    }

    #[test]
    fn story_grouping_keeps_shared_ids_together_and_unassigned_tabs_separate() {
        let groups = group_story_tabs(&[
            Some("191750".to_owned()),
            None,
            Some("192583".to_owned()),
            Some("191750".to_owned()),
            None,
        ]);
        assert_eq!(
            groups,
            vec![
                (Some("191750".to_owned()), vec![0, 3]),
                (Some("192583".to_owned()), vec![2]),
                (None, vec![1]),
                (None, vec![4]),
            ]
        );
    }
}

#[cfg(test)]
mod story_details_tests {
    use super::{
        decode_azure_cli_output, parse_default_ado_organization, parse_story_details_json,
    };

    #[test]
    fn parses_valid_work_item_and_converts_description_fields_to_text() {
        let response = r#"{"id":191750,"fields":{"System.Title":"Fix report totals","System.State":"Active","System.Description":"<p>First line &amp; second line.</p>","Microsoft.VSTS.Common.AcceptanceCriteria":"<ul><li>Totals match.</li></ul>"}}"#;
        let details =
            parse_story_details_json(response, "191750", "https://dev.azure.com/example-org")
                .unwrap();

        assert_eq!(details.title, "Fix report totals");
        assert_eq!(details.state, "Active");
        assert!(details.description.contains("First line & second line."));
        assert!(details.description.contains("Acceptance criteria"));
        assert!(details.description.contains("Totals match."));
        assert!(!details.description.contains("<p>"));
        assert_eq!(
            details.url,
            "https://dev.azure.com/example-org/_workitems/edit/191750"
        );
        assert!(
            parse_story_details_json(response, "191751", "https://dev.azure.com/example-org")
                .is_err()
        );
    }

    #[test]
    fn parses_only_supported_default_ado_organizations() {
        assert_eq!(
            parse_default_ado_organization(
                "[defaults]\norganization = https://dev.azure.com/example-org/\nproject = Example\n"
            )
            .as_deref(),
            Some("https://dev.azure.com/example-org")
        );
        assert_eq!(
            parse_default_ado_organization("organization = https://example-org.visualstudio.com\n")
                .as_deref(),
            Some("https://example-org.visualstudio.com")
        );
        assert_eq!(
            parse_default_ado_organization("organization = https://example.invalid\n"),
            None
        );
        assert_eq!(
            parse_default_ado_organization(
                "organization = https://evil&whoami/.visualstudio.com\n"
            ),
            None
        );
        assert_eq!(parse_default_ado_organization("project = Example\n"), None);
    }

    #[test]
    fn decodes_windows_azure_cli_output_fallback() {
        assert_eq!(
            decode_azure_cli_output(b"customer\x92s report"),
            "customer’s report"
        );
        assert_eq!(
            decode_azure_cli_output("customer’s report".as_bytes()),
            "customer’s report"
        );
    }

    #[test]
    fn parses_bug_reproduction_steps_as_details() {
        let response = r#"{"id":192672,"fields":{"System.Title":"Report failure","System.State":"Blocked","Microsoft.VSTS.TCM.ReproSteps":"<p>Run the report twice.</p>"}}"#;
        let details =
            parse_story_details_json(response, "192672", "https://dev.azure.com/example-org")
                .unwrap();
        assert!(details.description.contains("Reproduction steps"));
        assert!(details.description.contains("Run the report twice."));
    }
}

#[cfg(test)]
mod repo_tab_tests {
    use super::{
        Action, GitGuiApp, LaunchArguments, LaunchMode, OperationEffects, OperationOutcome,
        RepoTab, SavedSession, SpellCheckIssue, StoryAssignment, configure_citool_amend,
        configure_history_launch, file_column_size, file_list_split, parse_launch_arguments,
        read_session_file, write_session_file,
    };
    use git_gui_rust_core::{CloneMode, FileStatus, Repository, background_command};
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::mpsc;
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    fn text_shape_position(shape: &eframe::egui::Shape, label: &str) -> Option<eframe::egui::Pos2> {
        match shape {
            eframe::egui::Shape::Vec(shapes) => shapes
                .iter()
                .find_map(|shape| text_shape_position(shape, label)),
            eframe::egui::Shape::Text(text) if text.galley.text() == label => {
                Some(text.pos + text.galley.size() / 2.0)
            }
            _ => None,
        }
    }

    fn run_app_pointer_frame(
        context: &eframe::egui::Context,
        app: &mut GitGuiApp,
        click: Option<eframe::egui::Pos2>,
    ) -> Vec<eframe::egui::epaint::ClippedShape> {
        use eframe::egui;
        let events = click.map_or_else(Vec::new, |pos| {
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                },
            ]
        });
        let mut output = context.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1440.0, 900.0),
                )),
                events,
                ..Default::default()
            },
            |ui| app.ui(ui),
        );
        output.textures_delta.clear();
        output.shapes
    }

    fn wait_for_app_diff(context: &eframe::egui::Context, app: &mut GitGuiApp) {
        for _ in 0..400 {
            run_app_pointer_frame(context, app, None);
            if app.tabs[0].diff_receiver.is_none() {
                return;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        panic!("diff worker did not finish");
    }

    fn run_app_key_frame(
        context: &eframe::egui::Context,
        app: &mut GitGuiApp,
        key: eframe::egui::Key,
        modifiers: eframe::egui::Modifiers,
    ) {
        let mut output = context.run_ui(
            eframe::egui::RawInput {
                screen_rect: Some(eframe::egui::Rect::from_min_size(
                    eframe::egui::Pos2::ZERO,
                    eframe::egui::vec2(1000.0, 700.0),
                )),
                events: vec![
                    eframe::egui::Event::ModifiersChanged(modifiers),
                    eframe::egui::Event::Key {
                        key,
                        physical_key: Some(key),
                        pressed: true,
                        repeat: false,
                        modifiers,
                    },
                ],
                ..Default::default()
            },
            |ui| app.ui(ui),
        );
        output.textures_delta.clear();
    }

    #[test]
    fn command_line_citool_accepts_one_repository_and_rejects_unsupported_forms() {
        assert_eq!(
            parse_launch_arguments([std::ffi::OsString::from("citool")]).unwrap(),
            LaunchArguments {
                paths: Vec::new(),
                mode: LaunchMode::Citool,
                amend: false,
                revision: None,
                file_path: None,
                line: None,
            }
        );
        assert_eq!(
            parse_launch_arguments([
                std::ffi::OsString::from("citool"),
                std::ffi::OsString::from("repo"),
            ])
            .unwrap(),
            LaunchArguments {
                paths: vec![PathBuf::from("repo")],
                mode: LaunchMode::Citool,
                amend: false,
                revision: None,
                file_path: None,
                line: None,
            }
        );
        assert_eq!(
            parse_launch_arguments([
                std::ffi::OsString::from("citool"),
                std::ffi::OsString::from("--amend"),
                std::ffi::OsString::from("repo"),
            ])
            .unwrap(),
            LaunchArguments {
                paths: vec![PathBuf::from("repo")],
                mode: LaunchMode::Citool,
                amend: true,
                revision: None,
                file_path: None,
                line: None,
            }
        );
        assert_eq!(
            parse_launch_arguments([
                std::ffi::OsString::from("citool"),
                std::ffi::OsString::from("repo-one"),
                std::ffi::OsString::from("repo-two"),
            ])
            .unwrap_err(),
            "citool accepts at most one repository path."
        );
        assert!(
            parse_launch_arguments([
                std::ffi::OsString::from("citool"),
                std::ffi::OsString::from("--nocommit"),
            ])
            .unwrap_err()
            .contains("Unsupported citool option")
        );
        assert_eq!(
            parse_launch_arguments([
                std::ffi::OsString::from("repo-one"),
                std::ffi::OsString::from("repo-two"),
            ])
            .unwrap()
            .paths,
            vec![PathBuf::from("repo-one"), PathBuf::from("repo-two")]
        );
    }

    #[test]
    fn command_line_browser_and_blame_parse_revision_path_and_line() {
        let browser = parse_launch_arguments([
            std::ffi::OsString::from("browser"),
            std::ffi::OsString::from("HEAD~1"),
            std::ffi::OsString::from("src/main.rs"),
        ])
        .unwrap();
        assert_eq!(browser.mode, LaunchMode::Browser);
        assert_eq!(browser.revision.as_deref(), Some("HEAD~1"));
        assert_eq!(browser.file_path.as_deref(), Some(Path::new("src/main.rs")));

        let blame = parse_launch_arguments([
            std::ffi::OsString::from("blame"),
            std::ffi::OsString::from("--line=7"),
            std::ffi::OsString::from("HEAD"),
            std::ffi::OsString::from("src/main.rs"),
        ])
        .unwrap();
        assert_eq!(blame.mode, LaunchMode::Blame);
        assert_eq!(blame.line, Some(7));
        assert_eq!(blame.revision.as_deref(), Some("HEAD"));
        assert_eq!(blame.file_path.as_deref(), Some(Path::new("src/main.rs")));
        assert!(
            parse_launch_arguments([
                std::ffi::OsString::from("blame"),
                std::ffi::OsString::from("--line=0"),
                std::ffi::OsString::from("src/main.rs"),
            ])
            .is_err()
        );
    }

    #[test]
    fn history_launch_preloads_committed_file_and_blame_line() {
        let temp = TempRepository::new();
        temp.git(["init", "-q"]);
        temp.git(["config", "user.name", "Rust Git GUI Test"]);
        temp.git(["config", "user.email", "rust-gui@example.invalid"]);
        fs::write(temp.path.join("sample.txt"), "one\ntwo\nthree\n").unwrap();
        temp.git(["add", "sample.txt"]);
        temp.git(["commit", "-qm", "base"]);
        let mut app = GitGuiApp::new(Repository::open(&temp.path).unwrap());

        configure_history_launch(
            &mut app,
            LaunchMode::Browser,
            Some("HEAD"),
            Some(Path::new("sample.txt")),
            None,
        )
        .unwrap();
        let browser = app.tabs[0].file_browser.as_ref().unwrap();
        assert!(matches!(
            browser.preview,
            Some((ref path, super::FilePreview::Contents(ref contents)))
                if path == Path::new("sample.txt") && contents == "one\ntwo\nthree\n"
        ));

        configure_history_launch(
            &mut app,
            LaunchMode::Blame,
            Some("HEAD"),
            Some(Path::new("sample.txt")),
            Some(2),
        )
        .unwrap();
        let browser = app.tabs[0].file_browser.as_ref().unwrap();
        assert_eq!(browser.blame_scroll_to, Some(2));
        assert!(matches!(
            browser.preview,
            Some((_, super::FilePreview::Blame(ref lines))) if lines.len() == 3
        ));
    }

    #[test]
    fn citool_closes_and_returns_success_after_a_commit() {
        let temp = TempRepository::new();
        let mut app = GitGuiApp::new(Repository::open(&temp.path).unwrap());
        finish_operation(&mut app.tabs[0]);
        let (sender, receiver) = mpsc::channel();
        sender
            .send(OperationOutcome::Completed {
                effects: OperationEffects {
                    clear_commit_message: true,
                    ..OperationEffects::default()
                },
                refresh: None,
            })
            .unwrap();
        app.tabs[0].operation_receiver = Some(receiver);
        app.citool_mode = true;
        app.citool_result = Some(std::sync::Arc::new(std::sync::atomic::AtomicBool::new(
            false,
        )));
        let result = app.citool_result.as_ref().unwrap().clone();
        let context = eframe::egui::Context::default();

        // A completion arriving during tab rendering must reach the app's citool handling.
        let mut output = context.run_ui(Default::default(), |ui| {
            app.tabs[0].ui(ui);
        });
        output.textures_delta.clear();
        let mut output = context.run_ui(Default::default(), |ui| app.ui(ui));
        assert!(output.viewport_output.values().any(|viewport| {
            viewport
                .commands
                .contains(&eframe::egui::ViewportCommand::Close)
        }));
        output.textures_delta.clear();

        assert!(result.load(std::sync::atomic::Ordering::Acquire));
    }

    #[test]
    fn prepared_commit_messages_follow_sources_without_overwriting_drafts_or_amend() {
        let temp = TempRepository::new();
        temp.git(["config", "user.name", "Rust Git GUI Test"]);
        temp.git(["config", "user.email", "rust-git-gui@example.invalid"]);
        temp.git(["config", "commit.gpgsign", "false"]);
        temp.git(["commit", "--allow-empty", "-qm", "previous subject"]);
        temp.git(["config", "commit.template", "template.txt"]);
        fs::write(temp.path.join("template.txt"), "template subject\n").unwrap();
        let mut tab = RepoTab::new(Repository::open(&temp.path).unwrap());
        finish_operation(&mut tab);
        assert_eq!(tab.commit_message, "template subject");
        tab.execute(Action::SetAmend(true));
        finish_operation(&mut tab);
        fs::write(temp.path.join("template.txt"), "updated template\n").unwrap();
        tab.execute(Action::Refresh);
        finish_operation(&mut tab);
        assert_eq!(tab.commit_message, "previous subject");
        tab.execute(Action::SetAmend(false));
        finish_operation(&mut tab);
        assert_eq!(tab.commit_message, "template subject");
        tab.execute(Action::Refresh);
        finish_operation(&mut tab);
        assert_eq!(tab.commit_message, "updated template");

        let squash = temp.path.join(".git").join("SQUASH_MSG");
        fs::write(&squash, "squash subject\n").unwrap();
        tab.execute(Action::Refresh);
        tab.commit_message = "draft typed while refresh was running".to_owned();
        finish_operation(&mut tab);
        assert_eq!(tab.commit_message, "draft typed while refresh was running");
        tab.commit_message.clear();
        tab.execute(Action::Refresh);
        finish_operation(&mut tab);
        assert_eq!(tab.commit_message, "squash subject");

        let commit = tab.repository.recent_commits(1).unwrap().remove(0).hash;
        let merge_head = temp.path.join(".git").join("MERGE_HEAD");
        fs::write(&merge_head, format!("{commit}\n")).unwrap();
        fs::write(
            temp.path.join(".git").join("MERGE_MSG"),
            "merge subject\n\n# Conflicts:\n",
        )
        .unwrap();
        tab.execute(Action::Refresh);
        finish_operation(&mut tab);
        assert_eq!(tab.commit_message, "merge subject");
        fs::remove_file(merge_head).unwrap();
        tab.execute(Action::Refresh);
        finish_operation(&mut tab);
        assert_eq!(tab.commit_message, "squash subject");
        fs::remove_file(squash).unwrap();
        tab.execute(Action::Refresh);
        finish_operation(&mut tab);
        assert_eq!(tab.commit_message, "updated template");
        temp.git(["config", "--unset", "commit.template"]);
        tab.execute(Action::Refresh);
        finish_operation(&mut tab);
        assert!(tab.commit_message.is_empty());
    }

    #[test]
    fn detached_head_commit_requires_confirmation_and_keeps_the_submitted_draft() {
        let temp = TempRepository::new();
        temp.git(["config", "user.name", "Rust Git GUI Test"]);
        temp.git(["config", "user.email", "rust-git-gui@example.invalid"]);
        temp.git(["config", "commit.gpgsign", "false"]);
        fs::write(temp.path.join("tracked.txt"), "initial\n").unwrap();
        temp.git(["add", "tracked.txt"]);
        temp.git(["commit", "-qm", "initial"]);
        temp.git(["checkout", "--detach", "-q", "HEAD"]);
        fs::write(temp.path.join("tracked.txt"), "detached change\n").unwrap();
        temp.git(["add", "tracked.txt"]);

        let mut tab = RepoTab::new(Repository::open(&temp.path).unwrap());
        finish_operation(&mut tab);
        tab.commit_message = "detached draft".to_owned();
        tab.execute(Action::Commit);
        assert!(!tab.operation_running());
        let Some(confirmation) = tab.confirmation.take() else {
            panic!("detached commit should require confirmation");
        };
        assert!(matches!(
            &confirmation,
            super::Confirmation::Commit { message, amend: false } if message == "detached draft"
        ));
        tab.commit_message = "later edit".to_owned();
        tab.confirm(confirmation);
        finish_operation(&mut tab);
        let subject = background_command("git")
            .args(["log", "-1", "--format=%s"])
            .current_dir(&temp.path)
            .output()
            .unwrap();
        assert!(subject.status.success());
        assert_eq!(subject.stdout, b"detached draft\n");
        assert!(tab.commit_message.is_empty());
    }

    #[test]
    fn prepared_commit_message_errors_preserve_drafts_and_report_operation_success() {
        let temp = TempRepository::new();
        temp.git(["config", "user.name", "Rust Git GUI Test"]);
        temp.git(["config", "user.email", "rust-git-gui@example.invalid"]);
        temp.git(["config", "commit.gpgsign", "false"]);
        temp.git(["config", "commit.template", "missing template.txt"]);
        fs::write(temp.path.join("new.txt"), "contents\n").unwrap();
        let mut tab = RepoTab::new(Repository::open(&temp.path).unwrap());
        finish_operation(&mut tab);
        assert!(tab.status_message.contains("Commit message prefill failed"));
        assert!(tab.status_message.contains("missing template.txt"));
        assert!(
            tab.statuses
                .iter()
                .any(|status| status.path == Path::new("new.txt"))
        );
        tab.commit_message = "keep draft".to_owned();
        tab.execute(Action::SignOff);
        finish_operation(&mut tab);
        assert!(tab.status_message.contains("Added sign-off."));
        assert!(tab.commit_message.starts_with("keep draft\n"));
        assert!(
            tab.commit_message
                .contains("Signed-off-by: Rust Git GUI Test")
        );
        tab.execute(Action::Stage(PathBuf::from("new.txt")));
        finish_operation(&mut tab);
        assert!(tab.status_message.contains("missing template.txt"));
        assert!(tab.commit_message.starts_with("keep draft\n"));
        tab.execute(Action::Commit);
        assert!(finish_operation(&mut tab));
        assert!(tab.status_message.contains("Committed: keep draft"));
        assert!(tab.status_message.contains("missing template.txt"));
        assert!(tab.commit_message.is_empty());
        tab.commit_message = "post-commit draft".to_owned();
        fs::write(
            temp.path.join("missing template.txt"),
            "recovered template\n",
        )
        .unwrap();
        tab.execute(Action::Refresh);
        finish_operation(&mut tab);
        assert_eq!(tab.commit_message, "post-commit draft");
        tab.commit_message.clear();
        tab.execute(Action::Refresh);
        finish_operation(&mut tab);
        assert_eq!(tab.commit_message, "recovered template");
    }

    #[test]
    fn prepared_commit_messages_leave_hooks_at_commit_time_and_reload_after_success() {
        let temp = TempRepository::new();
        temp.git(["config", "user.name", "Rust Git GUI Test"]);
        temp.git(["config", "user.email", "rust-git-gui@example.invalid"]);
        temp.git(["config", "commit.gpgsign", "false"]);
        temp.git(["config", "commit.template", "template.txt"]);
        temp.git(["config", "core.hooksPath", ".git/hooks"]);
        fs::write(temp.path.join("template.txt"), "template subject\n").unwrap();
        for (name, script) in [
            (
                "prepare-commit-msg",
                r#"#!/bin/sh
printf '%s\n' "prepare:$2" >> hook-calls.txt
printf '\nhook addition\n' >> "$1"
"#,
            ),
            (
                "commit-msg",
                r#"#!/bin/sh
printf '%s\n' check >> hook-calls.txt
if test -f reject-commit; then
    echo 'deliberate hook rejection' >&2
    exit 1
fi
"#,
            ),
        ] {
            let path = temp.path.join(".git").join("hooks").join(name);
            fs::write(&path, script).unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
            }
        }
        let mut tab = RepoTab::new(Repository::open(&temp.path).unwrap());
        finish_operation(&mut tab);
        assert_eq!(tab.commit_message, "template subject");
        let calls = temp.path.join("hook-calls.txt");
        assert!(
            !calls.exists(),
            "prefilling a draft must not run commit hooks"
        );
        temp.git(["add", "template.txt"]);
        tab.commit_message = "final subject".to_owned();
        fs::write(temp.path.join("reject-commit"), "").unwrap();
        tab.execute(Action::Commit);
        assert!(!finish_operation(&mut tab));
        assert!(tab.status_message.contains("deliberate hook rejection"));
        assert_eq!(tab.commit_message, "final subject");
        fs::remove_file(temp.path.join("reject-commit")).unwrap();
        tab.execute(Action::Commit);
        assert!(finish_operation(&mut tab));
        assert_eq!(
            tab.repository.last_commit_message().unwrap(),
            "final subject\n\nhook addition"
        );
        assert_eq!(tab.commit_message, "template subject");
        assert_eq!(
            fs::read_to_string(calls)
                .unwrap()
                .lines()
                .collect::<Vec<_>>(),
            vec!["prepare:message", "check", "prepare:message", "check"]
        );
    }

    #[test]
    fn amend_checkbox_loads_previous_message_and_restores_the_new_commit_draft() {
        use eframe::egui;

        fn frame(
            context: &egui::Context,
            tab: &mut RepoTab,
            click: Option<egui::Pos2>,
        ) -> Vec<egui::epaint::ClippedShape> {
            let events = click.map_or_else(Vec::new, |pos| {
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        modifiers: egui::Modifiers::NONE,
                    },
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed: false,
                        modifiers: egui::Modifiers::NONE,
                    },
                ]
            });
            let mut output = context.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1440.0, 900.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| {
                    tab.ui(ui);
                },
            );
            output.textures_delta.clear();
            output.shapes
        }
        fn checkbox(shapes: &[egui::epaint::ClippedShape]) -> egui::Pos2 {
            shapes
                .iter()
                .find_map(|shape| text_shape_position(&shape.shape, "Amend Last Commit"))
                .expect("amend checkbox should be visible")
        }

        let temp = TempRepository::new();
        temp.git(["config", "user.name", "Rust Git GUI Test"]);
        temp.git(["config", "user.email", "rust-git-gui@example.invalid"]);
        temp.git(["config", "commit.gpgsign", "false"]);
        fs::write(temp.path.join("tracked.txt"), "initial\n").unwrap();
        temp.git(["add", "--all"]);
        temp.git(["commit", "-qm", "previous subject\n\nprevious body"]);
        let hook = temp
            .path
            .join(".git")
            .join("hooks")
            .join("prepare-commit-msg");
        fs::write(
            &hook,
            "#!/bin/sh\nif [ -z \"$2\" ]; then printf '%s\\n' 'hook replacement' > \"$1\"; fi\n",
        )
        .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut permissions = fs::metadata(&hook).unwrap().permissions();
            permissions.set_mode(0o755);
            fs::set_permissions(&hook, permissions).unwrap();
        }
        let mut tab = RepoTab::new(Repository::open(&temp.path).unwrap());
        finish_operation(&mut tab);
        tab.commits.clear();
        let draft = "new draft  \n\nkeep this body\n";
        tab.commit_message = draft.to_owned();
        let before = tab.repository.status().unwrap();
        let context = egui::Context::default();
        frame(&context, &mut tab, None);
        let shapes = frame(&context, &mut tab, None);
        frame(&context, &mut tab, Some(checkbox(&shapes)));
        assert!(tab.operation_running());
        assert!(
            !tab.amend,
            "amend mode should not be enabled until preparation succeeds"
        );
        assert_eq!(tab.commit_message, draft);
        finish_operation(&mut tab);
        assert!(tab.amend);
        assert_eq!(tab.commit_message, "previous subject\n\nprevious body");
        assert_eq!(tab.new_commit_draft.as_deref(), Some(draft));
        tab.commit_message.push_str("\n\namend-only edit");
        let shapes = frame(&context, &mut tab, None);
        frame(&context, &mut tab, Some(checkbox(&shapes)));
        assert!(!tab.amend);
        assert!(tab.operation_running());
        finish_operation(&mut tab);
        assert_eq!(tab.commit_message, "hook replacement");
        assert!(tab.new_commit_draft.is_none());
        assert_eq!(tab.repository.status().unwrap(), before);
        assert_eq!(
            tab.repository.last_commit_message().unwrap(),
            "previous subject\n\nprevious body"
        );
        fs::remove_file(&hook).unwrap();

        tab.execute(Action::SetAmend(true));
        finish_operation(&mut tab);
        tab.commit_message = " \t".to_owned();
        tab.execute(Action::Commit);
        finish_operation(&mut tab);
        assert!(tab.status_message.contains("must not be empty"));
        assert!(tab.amend);
        assert_eq!(tab.commit_message, " \t");
        assert_eq!(tab.new_commit_draft.as_deref(), Some("hook replacement"));
        tab.commit_message = "amended subject".to_owned();
        tab.execute(Action::Commit);
        finish_operation(&mut tab);
        assert_eq!(
            tab.repository.last_commit_message().unwrap(),
            "amended subject"
        );
        assert!(!tab.amend);
        assert!(tab.commit_message.is_empty());
        assert!(tab.new_commit_draft.is_none());
    }

    #[test]
    fn amend_preparation_errors_preserve_the_draft_and_merge_refresh_restores_it() {
        let temp = TempRepository::new();
        let mut tab = RepoTab::new(Repository::open(&temp.path).unwrap());
        finish_operation(&mut tab);
        tab.commit_message = "keep draft".to_owned();
        tab.execute(Action::SetAmend(true));
        finish_operation(&mut tab);
        assert!(tab.status_message.contains("previous commit"));
        assert!(!tab.amend);
        assert_eq!(tab.commit_message, "keep draft");
        assert!(tab.new_commit_draft.is_none());
        temp.git(["config", "user.name", "Rust Git GUI Test"]);
        temp.git(["config", "user.email", "rust-git-gui@example.invalid"]);
        temp.git(["config", "commit.gpgsign", "false"]);
        temp.git(["commit", "--allow-empty", "-qm", "previous subject"]);
        tab.execute(Action::SetAmend(true));
        finish_operation(&mut tab);
        assert!(tab.amend);
        assert_eq!(tab.commit_message, "previous subject");
        let commit = tab.repository.recent_commits(1).unwrap().remove(0).hash;
        fs::write(
            temp.path.join(".git").join("MERGE_HEAD"),
            format!("{commit}\n"),
        )
        .unwrap();
        tab.execute(Action::Refresh);
        finish_operation(&mut tab);
        assert!(tab.merge_in_progress);
        assert!(!tab.amend);
        assert_eq!(tab.commit_message, "keep draft");
        assert!(tab.new_commit_draft.is_none());
        tab.execute(Action::SetAmend(true));
        finish_operation(&mut tab);
        assert!(tab.status_message.contains("merge is in progress"));
        assert!(!tab.amend);
        assert_eq!(tab.commit_message, "keep draft");
    }

    #[test]
    fn citool_amend_prefills_the_last_message_and_requires_existing_history() {
        let temp = TempRepository::new();
        temp.git(["config", "user.name", "Rust Git GUI Test"]);
        temp.git(["config", "user.email", "rust-git-gui@example.invalid"]);
        fs::write(temp.path.join("tracked.txt"), "contents\n").unwrap();
        temp.git(["add", "tracked.txt"]);
        temp.git(["commit", "-qm", "previous subject\n\nprevious body"]);
        let mut app = GitGuiApp::new(Repository::open(&temp.path).unwrap());
        finish_operation(&mut app.tabs[0]);

        configure_citool_amend(&mut app).unwrap();
        assert!(app.tabs[0].amend);
        assert_eq!(
            app.tabs[0].commit_message,
            "previous subject\n\nprevious body"
        );
        app.tabs[0].execute(Action::SetAmend(false));
        finish_operation(&mut app.tabs[0]);
        assert!(!app.tabs[0].amend);
        assert!(app.tabs[0].commit_message.is_empty());

        let empty = TempRepository::new();
        let mut app = GitGuiApp::new(Repository::open(&empty.path).unwrap());
        finish_operation(&mut app.tabs[0]);
        assert!(
            configure_citool_amend(&mut app)
                .unwrap_err()
                .to_string()
                .contains("previous commit")
        );
    }

    #[test]
    fn ctrl_t_stages_selected_file_and_ctrl_enter_commits() {
        let temp = TempRepository::new();
        temp.git(["config", "user.name", "Rust Git GUI Test"]);
        temp.git(["config", "user.email", "rust-git-gui@example.invalid"]);
        fs::write(temp.path.join("untracked.txt"), "new contents\n").unwrap();
        let mut app = GitGuiApp::new(Repository::open(&temp.path).unwrap());
        finish_operation(&mut app.tabs[0]);
        let path = PathBuf::from("untracked.txt");
        app.tabs[0].selection = Some(super::Selection::File {
            path: path.clone(),
            staged: false,
            index_status: '?',
        });

        let context = eframe::egui::Context::default();
        run_app_key_frame(
            &context,
            &mut app,
            eframe::egui::Key::T,
            eframe::egui::Modifiers::CTRL,
        );
        assert!(app.tabs[0].operation_running());
        finish_operation(&mut app.tabs[0]);
        assert!(app.tabs[0].statuses[0].is_staged());

        app.tabs[0].commit_message = "keyboard shortcut commit".to_owned();
        run_app_key_frame(
            &context,
            &mut app,
            eframe::egui::Key::Enter,
            eframe::egui::Modifiers::CTRL,
        );
        assert!(app.tabs[0].operation_running());
        assert!(finish_operation(&mut app.tabs[0]));
        assert_eq!(
            app.tabs[0].status_message,
            "Committed: keyboard shortcut commit"
        );
    }

    #[test]
    fn ctrl_s_adds_git_committer_signoff_once() {
        let temp = TempRepository::new();
        temp.git(["config", "user.name", "Rust Developer"]);
        temp.git(["config", "user.email", "rust@example.invalid"]);
        let mut app = GitGuiApp::new(Repository::open(&temp.path).unwrap());
        finish_operation(&mut app.tabs[0]);
        app.tabs[0].commit_message = "A change".to_owned();
        let context = eframe::egui::Context::default();

        run_app_key_frame(
            &context,
            &mut app,
            eframe::egui::Key::S,
            eframe::egui::Modifiers::CTRL,
        );
        assert!(app.tabs[0].operation_running());
        finish_operation(&mut app.tabs[0]);
        assert_eq!(
            app.tabs[0].commit_message,
            "A change\n\nSigned-off-by: Rust Developer <rust@example.invalid>"
        );

        run_app_key_frame(
            &context,
            &mut app,
            eframe::egui::Key::S,
            eframe::egui::Modifiers::CTRL,
        );
        finish_operation(&mut app.tabs[0]);
        assert_eq!(
            app.tabs[0].commit_message,
            "A change\n\nSigned-off-by: Rust Developer <rust@example.invalid>"
        );
        assert_eq!(app.tabs[0].status_message, "Sign-off already present.");
    }

    #[test]
    fn f5_rescans_active_tab_and_shift_f5_rescans_all_tabs() {
        let first = TempRepository::new();
        let second = TempRepository::new();
        let mut app = GitGuiApp::new(Repository::open(&first.path).unwrap());
        finish_operation(&mut app.tabs[0]);
        app.tabs
            .push(RepoTab::new(Repository::open(&second.path).unwrap()));
        finish_operation(&mut app.tabs[1]);
        let context = eframe::egui::Context::default();

        run_app_key_frame(
            &context,
            &mut app,
            eframe::egui::Key::F5,
            eframe::egui::Modifiers::default(),
        );
        assert!(app.tabs[0].operation_running());
        assert!(!app.tabs[1].operation_running());
        finish_operation(&mut app.tabs[0]);

        run_app_key_frame(
            &context,
            &mut app,
            eframe::egui::Key::R,
            eframe::egui::Modifiers::CTRL,
        );
        assert!(app.tabs[0].operation_running());
        assert!(!app.tabs[1].operation_running());
        finish_operation(&mut app.tabs[0]);

        run_app_key_frame(
            &context,
            &mut app,
            eframe::egui::Key::F5,
            eframe::egui::Modifiers {
                shift: true,
                ..Default::default()
            },
        );
        assert!(app.tabs.iter().all(RepoTab::operation_running));
        finish_operation(&mut app.tabs[0]);
        finish_operation(&mut app.tabs[1]);
    }

    #[cfg(windows)]
    #[test]
    fn background_test_commands_do_not_show_a_console_window() {
        let output = background_command("powershell.exe")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                r#"Add-Type 'using System; using System.Runtime.InteropServices; public static class ConsoleProbe { [DllImport("kernel32.dll")] public static extern IntPtr GetConsoleWindow(); [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr hwnd); }'; $handle = [ConsoleProbe]::GetConsoleWindow(); if ($handle -ne [IntPtr]::Zero -and [ConsoleProbe]::IsWindowVisible($handle)) { exit 1 }"#,
            ])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "background command showed a console or failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    #[test]
    fn branch_worker_loads_branches_and_discards_superseded_requests() {
        let temp = TempRepository::new();
        temp.git(["config", "user.name", "Rust Git GUI Test"]);
        temp.git(["config", "user.email", "rust-git-gui@example.invalid"]);
        fs::write(temp.path.join("tracked.txt"), "contents\n").unwrap();
        temp.git(["add", "tracked.txt"]);
        temp.git(["commit", "-qm", "initial"]);
        temp.git(["branch", "feature/test"]);
        temp.git(["update-ref", "refs/remotes/origin/feature/test", "HEAD"]);
        temp.git(["config", "gui.basebranches", "feature/test"]);
        temp.git(["config", "guitool.check-@BASE@.cmd", "printf @BASE@"]);
        let mut tab = RepoTab::new(Repository::open(&temp.path).unwrap());
        let (old_sender, old_receiver) = mpsc::channel();
        tab.branches_receiver = Some(old_receiver);
        tab.request_branches();
        assert!(
            old_sender
                .send(Ok(super::BranchData {
                    local: vec!["stale".to_owned()],
                    remote: Vec::new(),
                    tags: Vec::new(),
                    unmerged_revisions: Ok(Vec::new()),
                    tools: Ok((Vec::new(), None)),
                }))
                .is_err()
        );
        assert!(tab.branches.is_empty());
        let data = tab
            .branches_receiver
            .as_ref()
            .unwrap()
            .recv_timeout(Duration::from_secs(10))
            .unwrap()
            .unwrap();
        assert!(data.local.iter().any(|branch| branch == "feature/test"));
        assert!(
            data.remote
                .iter()
                .any(|branch| branch == "refs/remotes/origin/feature/test")
        );
        let tools = data.tools.unwrap();
        assert_eq!(tools.1.as_deref(), Some("feature/test"));
        assert_eq!(
            tools
                .0
                .iter()
                .find(|tool| tool.config.name == "check-@BASE@")
                .unwrap()
                .display_name,
            "check-feature/test"
        );
        let (sender, receiver) = mpsc::channel();
        tab.branches_receiver = Some(receiver);
        let unmerged_revisions = data.unmerged_revisions.unwrap();
        sender
            .send(Ok(super::BranchData {
                local: data.local,
                remote: data.remote,
                tags: data.tags,
                unmerged_revisions: Ok(unmerged_revisions),
                tools: Ok(tools),
            }))
            .unwrap();
        tab.poll_branches(&eframe::egui::Context::default());
        assert!(tab.branches.iter().any(|branch| branch == "feature/test"));
        assert_eq!(
            tab.gui_tools
                .iter()
                .find(|tool| tool.config.name == "check-@BASE@")
                .unwrap()
                .command,
            "printf feature/test"
        );
        tab.selected_branch = "refs/remotes/origin/feature/test".to_owned();
        assert_eq!(tab.selected_branch_label(), "origin/feature/test (remote)");
        assert!(tab.branches_receiver.is_none());
    }

    #[test]
    fn branch_worker_reports_failure_and_disconnect() {
        let temp = TempRepository::new();
        let mut tab = RepoTab::new(Repository::open(&temp.path).unwrap());
        let context = eframe::egui::Context::default();
        let (sender, receiver) = mpsc::channel();
        tab.branches_receiver = Some(receiver);
        sender.send(Err("branch error".to_owned())).unwrap();
        tab.poll_branches(&context);
        assert_eq!(tab.status_message, "branch error");
        assert!(tab.branches_receiver.is_none());

        let (sender, receiver) = mpsc::channel();
        tab.branches_receiver = Some(receiver);
        drop(sender);
        tab.poll_branches(&context);
        assert_eq!(
            tab.status_message,
            "Branch worker stopped before returning a result."
        );
        assert!(tab.branches_receiver.is_none());
    }

    #[test]
    fn history_worker_loads_commits_and_discards_superseded_requests() {
        let temp = TempRepository::new();
        temp.git(["config", "user.name", "Rust Git GUI Test"]);
        temp.git(["config", "user.email", "rust-git-gui@example.invalid"]);
        fs::write(temp.path.join("tracked.txt"), "contents\n").unwrap();
        temp.git(["add", "tracked.txt"]);
        temp.git(["commit", "-qm", "history test"]);
        let mut tab = RepoTab::new(Repository::open(&temp.path).unwrap());
        let (old_sender, old_receiver) = mpsc::channel();
        tab.commits_receiver = Some(old_receiver);
        tab.request_commits();
        assert!(old_sender.send(Ok(Vec::new())).is_err());
        let commits = tab
            .commits_receiver
            .as_ref()
            .unwrap()
            .recv_timeout(Duration::from_secs(10))
            .unwrap()
            .unwrap();
        assert_eq!(commits.len(), 1);
        assert_eq!(commits[0].subject, "history test");
        let (sender, receiver) = mpsc::channel();
        tab.commits_receiver = Some(receiver);
        sender.send(Ok(commits)).unwrap();
        tab.poll_commits(&eframe::egui::Context::default());
        assert_eq!(tab.commits[0].subject, "history test");
        assert!(tab.commits_receiver.is_none());
    }

    #[test]
    fn history_worker_reports_failure_and_disconnect() {
        let temp = TempRepository::new();
        let mut tab = RepoTab::new(Repository::open(&temp.path).unwrap());
        let context = eframe::egui::Context::default();
        let (sender, receiver) = mpsc::channel();
        tab.commits_receiver = Some(receiver);
        sender.send(Err("history error".to_owned())).unwrap();
        tab.poll_commits(&context);
        assert_eq!(tab.status_message, "history error");
        assert!(tab.commits_receiver.is_none());

        let (sender, receiver) = mpsc::channel();
        tab.commits_receiver = Some(receiver);
        drop(sender);
        tab.poll_commits(&context);
        assert_eq!(
            tab.status_message,
            "History worker stopped before returning a result."
        );
        assert!(tab.commits_receiver.is_none());
    }

    #[test]
    fn submodule_controls_block_partial_actions_and_open_a_deduplicated_tab() {
        use eframe::egui;

        let temp = TempRepository::new();
        let module = "nested module";
        temp.git(["config", "user.name", "Rust Git GUI Test"]);
        temp.git(["config", "user.email", "rust-git-gui@example.invalid"]);
        temp.git(["config", "commit.gpgsign", "false"]);
        temp.git(["init", "-q", module]);
        temp.git([
            "-C",
            module,
            "-c",
            "user.name=Rust Git GUI Test",
            "-c",
            "user.email=rust-git-gui@example.invalid",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "--allow-empty",
            "-qm",
            "module initial",
        ]);
        temp.git(["add", module]);
        temp.git(["commit", "-qm", "parent initial"]);
        temp.git([
            "-C",
            module,
            "-c",
            "user.name=Rust Git GUI Test",
            "-c",
            "user.email=rust-git-gui@example.invalid",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "--allow-empty",
            "-qm",
            "module update",
        ]);
        let mut app = GitGuiApp::new(Repository::open(&temp.path).unwrap());
        finish_operation(&mut app.tabs[0]);
        app.tabs[0].commit_message = "keep parent draft".to_owned();
        app.tabs[0].selection = Some(super::Selection::File {
            path: PathBuf::from(module),
            staged: false,
            index_status: ' ',
        });
        app.tabs[0].diff_receiver = None;
        let short_diff = background_command("git")
            .args(["diff", "--submodule=short", "--", module])
            .current_dir(&temp.path)
            .output()
            .unwrap();
        assert!(short_diff.status.success());
        app.tabs[0].set_diff(String::from_utf8(short_diff.stdout).unwrap());
        assert!(super::diff_hunk_count(&app.tabs[0].diff) > 0);
        let before = app.tabs[0].repository.status().unwrap();
        let context = egui::Context::default();
        fn frame(
            context: &egui::Context,
            app: &mut GitGuiApp,
            click: Option<egui::Pos2>,
        ) -> Vec<egui::epaint::ClippedShape> {
            let events = click.map_or_else(Vec::new, |pos| {
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        modifiers: egui::Modifiers::NONE,
                    },
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed: false,
                        modifiers: egui::Modifiers::NONE,
                    },
                ]
            });
            let mut output = context.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1440.0, 900.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| app.ui(ui),
            );
            output.textures_delta.clear();
            output.shapes
        }
        for _ in 0..3 {
            frame(&context, &mut app, None);
        }
        app.tabs[0].execute(super::Action::ToggleSubmodule(PathBuf::from(module)));
        assert!(app.tabs[0].operation_running());
        finish_operation(&mut app.tabs[0]);
        assert!(
            app.tabs[0]
                .expanded_submodules
                .contains_key(Path::new(module))
        );
        let shapes = frame(&context, &mut app, None);
        assert!(
            shapes
                .iter()
                .any(|shape| text_shape_position(&shape.shape, "−").is_some())
        );
        app.tabs[0].execute(super::Action::ToggleSubmodule(PathBuf::from(module)));
        assert!(
            !app.tabs[0]
                .expanded_submodules
                .contains_key(Path::new(module))
        );
        for label in [
            "Stage Hunk",
            "Revert Hunk",
            "Stage Line",
            "Revert Line",
            "Open Submodule",
        ] {
            let shapes = frame(&context, &mut app, None);
            let position = shapes
                .iter()
                .find_map(|shape| text_shape_position(&shape.shape, label))
                .unwrap_or_else(|| panic!("missing {label}"));
            frame(&context, &mut app, Some(position));
            if label != "Open Submodule" {
                assert!(
                    !app.tabs[0].operation_running(),
                    "{label} must be disabled for gitlinks"
                );
            }
        }
        assert_eq!(app.tabs.len(), 2);
        assert_eq!(app.active_tab, 1);
        finish_operation(&mut app.tabs[1]);
        assert_eq!(
            app.tabs[1].repository.root().canonicalize().unwrap(),
            temp.path.join(module).canonicalize().unwrap()
        );
        app.active_tab = 0;
        app.open_submodule_tab(Path::new(module));
        assert_eq!(app.tabs.len(), 2);
        assert_eq!(app.active_tab, 1);
        assert_eq!(app.tabs[0].commit_message, "keep parent draft");
        assert_eq!(app.tabs[0].repository.status().unwrap(), before);
        app.active_tab = 0;
        app.open_submodule_tab(Path::new("not initialized"));
        assert_eq!(app.active_tab, 0);
        assert_eq!(app.tabs.len(), 2);
        assert!(app.open_error.contains("not initialized"));
    }

    #[test]
    fn undo_last_revert_is_single_step_tab_local_and_retained_after_failure() {
        use eframe::egui;

        let temp = TempRepository::new();
        temp.git(["config", "user.name", "Rust Git GUI Test"]);
        temp.git(["config", "user.email", "rust-git-gui@example.invalid"]);
        temp.git(["config", "commit.gpgsign", "false"]);
        temp.git(["config", "core.autocrlf", "false"]);
        fs::write(temp.path.join("tracked.txt"), "base\n").unwrap();
        temp.git(["add", "tracked.txt"]);
        temp.git(["commit", "-qm", "base"]);
        fs::write(temp.path.join("tracked.txt"), "base\nfirst\nsecond\n").unwrap();
        let mut app = GitGuiApp::new(Repository::open(&temp.path).unwrap());
        finish_operation(&mut app.tabs[0]);
        app.tabs[0].commit_message = "keep draft".to_owned();
        app.tabs[0].selection = Some(super::Selection::File {
            path: PathBuf::from("tracked.txt"),
            staged: false,
            index_status: ' ',
        });
        app.tabs[0].diff_receiver = None;
        let diff = app.tabs[0].repository.diff("tracked.txt", false).unwrap();
        app.tabs[0].set_diff(diff);
        let context = egui::Context::default();
        for _ in 0..3 {
            frame(&context, &mut app, None);
        }
        let shapes = frame(&context, &mut app, None);
        let revert = shapes
            .iter()
            .find_map(|shape| text_shape_position(&shape.shape, "Revert Hunk"))
            .unwrap();
        frame(&context, &mut app, Some(revert));
        assert!(matches!(
            app.tabs[0].confirmation,
            Some(super::Confirmation::RevertHunk { .. })
        ));
        assert!(!app.tabs[0].operation_running());
        for _ in 0..3 {
            frame(&context, &mut app, None);
        }
        let shapes = frame(&context, &mut app, None);
        let cancel = shapes
            .iter()
            .find_map(|shape| text_shape_position(&shape.shape, "Cancel"))
            .unwrap();
        frame(&context, &mut app, Some(cancel));
        assert!(app.tabs[0].confirmation.is_none());
        assert!(!app.tabs[0].operation_running());
        assert_eq!(
            fs::read_to_string(temp.path.join("tracked.txt")).unwrap(),
            "base\nfirst\nsecond\n"
        );
        for revert_hunk in [false, true] {
            let tab = &mut app.tabs[0];
            let action = if revert_hunk {
                tab.diff_receiver = None;
                let diff = tab.repository.diff("tracked.txt", false).unwrap();
                tab.set_diff(diff);
                Action::AskRevertHunk {
                    path: PathBuf::from("tracked.txt"),
                    hunk_index: 0,
                }
            } else {
                Action::AskRevertLine {
                    path: PathBuf::from("tracked.txt"),
                    change_index: 1,
                    expected_line: "+second".to_owned(),
                }
            };
            tab.execute(action);
            assert!(!tab.operation_running());
            let confirmation = tab.confirmation.take().unwrap();
            tab.confirm(confirmation);
            assert!(tab.operation_running());
            finish_operation(tab);
            assert!(tab.last_revert.is_some());
        }
        assert_eq!(
            fs::read_to_string(temp.path.join("tracked.txt")).unwrap(),
            "base\n"
        );
        let last_revert = app.tabs[0].last_revert.clone().unwrap();
        fs::write(temp.path.join("tracked.txt"), "base\nthird\n").unwrap();
        app.tabs[0].diff_receiver = None;
        let diff = app.tabs[0].repository.diff("tracked.txt", false).unwrap();
        app.tabs[0].set_diff(diff);
        app.tabs[0].execute(Action::AskRevertHunk {
            path: PathBuf::from("tracked.txt"),
            hunk_index: 0,
        });
        fs::write(temp.path.join("tracked.txt"), "base\nexternal edit\n").unwrap();
        let confirmation = app.tabs[0].confirmation.take().unwrap();
        app.tabs[0].confirm(confirmation);
        finish_operation(&mut app.tabs[0]);
        assert!(app.tabs[0].status_message.contains("selected hunk changed"));
        assert!(std::sync::Arc::ptr_eq(
            app.tabs[0].last_revert.as_ref().unwrap(),
            &last_revert
        ));
        assert_eq!(
            fs::read_to_string(temp.path.join("tracked.txt")).unwrap(),
            "base\nexternal edit\n"
        );
        fs::write(temp.path.join("tracked.txt"), "base\n").unwrap();
        let other = TempRepository::new();
        app.active_tab = app.add_repository(Repository::open(&other.path).unwrap());
        finish_operation(&mut app.tabs[1]);
        app.tabs[1].execute(Action::UndoLastRevert);
        assert!(!app.tabs[1].operation_running());
        assert!(app.tabs[1].status_message.contains("no revert"));
        assert!(app.tabs[0].last_revert.is_some());
        app.active_tab = 0;
        fs::write(temp.path.join("tracked.txt"), "later edit\n").unwrap();
        app.tabs[0].execute(Action::UndoLastRevert);
        finish_operation(&mut app.tabs[0]);
        assert!(app.tabs[0].status_message.contains("file changed since"));
        assert!(app.tabs[0].last_revert.is_some());
        assert_eq!(
            fs::read_to_string(temp.path.join("tracked.txt")).unwrap(),
            "later edit\n"
        );
        fs::write(temp.path.join("tracked.txt"), "base\n").unwrap();
        fn frame(
            context: &egui::Context,
            app: &mut GitGuiApp,
            click: Option<egui::Pos2>,
        ) -> Vec<egui::epaint::ClippedShape> {
            let events = click.map_or_else(Vec::new, |pos| {
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        modifiers: egui::Modifiers::NONE,
                    },
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed: false,
                        modifiers: egui::Modifiers::NONE,
                    },
                ]
            });
            let mut output = context.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1440.0, 900.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| app.ui(ui),
            );
            output.textures_delta.clear();
            output.shapes
        }
        for _ in 0..3 {
            frame(&context, &mut app, None);
        }
        let shapes = frame(&context, &mut app, None);
        let undo = shapes
            .iter()
            .find_map(|shape| text_shape_position(&shape.shape, "Undo Last Revert"))
            .unwrap();
        frame(&context, &mut app, Some(undo));
        assert!(app.tabs[0].operation_running());
        finish_operation(&mut app.tabs[0]);
        assert!(app.tabs[0].last_revert.is_none());
        assert_eq!(
            fs::read_to_string(temp.path.join("tracked.txt")).unwrap(),
            "base\nfirst\n"
        );
        assert!(
            app.tabs[0]
                .repository
                .diff("tracked.txt", true)
                .unwrap()
                .is_empty()
        );
        assert_eq!(app.tabs[0].commit_message, "keep draft");
        assert!(app.tabs[1].last_revert.is_none());
    }

    #[test]
    fn spelling_button_reports_disabled_dictionary_and_suggestions_preserve_the_draft() {
        let temp = TempRepository::new();
        temp.git(["config", "user.name", "Rust Git GUI Test"]);
        temp.git(["config", "user.email", "rust-git-gui@example.invalid"]);
        temp.git(["config", "gui.spellingdictionary", "none"]);
        let mut app = GitGuiApp::new(Repository::open(&temp.path).unwrap());
        finish_operation(&mut app.tabs[0]);
        let context = eframe::egui::Context::default();
        for _ in 0..3 {
            run_app_pointer_frame(&context, &mut app, None);
        }
        let shapes = run_app_pointer_frame(&context, &mut app, None);
        let check = shapes
            .iter()
            .find_map(|shape| text_shape_position(&shape.shape, "Check Spelling"))
            .unwrap();
        run_app_pointer_frame(&context, &mut app, Some(check));
        assert!(app.tabs[0].operation_running());
        finish_operation(&mut app.tabs[0]);
        assert!(
            app.tabs[0]
                .status_message
                .contains("disabled by gui.spellingdictionary=none")
        );

        app.tabs[0].commit_message = "Fix teh café\nsecond teh line\n".to_owned();
        let issue = SpellCheckIssue {
            line: 1,
            word: "teh".to_owned(),
            character_offset: 5,
            suggestions: vec!["the".to_owned()],
        };
        app.tabs[0].spelling_result =
            Some((app.tabs[0].commit_message.clone(), vec![issue.clone()]));
        let spelling_frame = |app: &mut GitGuiApp, click: Option<eframe::egui::Pos2>| {
            let events = click.map_or_else(Vec::new, |pos| {
                vec![
                    eframe::egui::Event::PointerMoved(pos),
                    eframe::egui::Event::PointerButton {
                        pos,
                        button: eframe::egui::PointerButton::Primary,
                        pressed: true,
                        modifiers: eframe::egui::Modifiers::NONE,
                    },
                    eframe::egui::Event::PointerButton {
                        pos,
                        button: eframe::egui::PointerButton::Primary,
                        pressed: false,
                        modifiers: eframe::egui::Modifiers::NONE,
                    },
                ]
            });
            let mut output = context.run_ui(
                eframe::egui::RawInput {
                    screen_rect: Some(eframe::egui::Rect::from_min_size(
                        eframe::egui::Pos2::ZERO,
                        eframe::egui::vec2(1440.0, 900.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| app.tabs[0].show_spelling_window(ui.ctx()),
            );
            output.textures_delta.clear();
            output.shapes
        };
        for _ in 0..3 {
            spelling_frame(&mut app, None);
        }
        let shapes = spelling_frame(&mut app, None);
        let suggestion = shapes
            .iter()
            .find_map(|shape| text_shape_position(&shape.shape, "the"))
            .unwrap();
        spelling_frame(&mut app, Some(suggestion));
        assert_eq!(
            app.tabs[0].commit_message,
            "Fix the café\nsecond teh line\n"
        );
        assert!(app.tabs[0].spelling_result.is_none());

        app.tabs[0].spelling_result = Some(("Fix teh café\n".to_owned(), vec![issue]));
        app.tabs[0].commit_message = "User edited the draft\n".to_owned();
        let shapes = spelling_frame(&mut app, None);
        assert!(shapes.iter().any(|shape| {
            text_shape_position(
                &shape.shape,
                "The commit message changed. Run Check Spelling again before applying suggestions.",
            )
            .is_some()
        }));
        assert!(
            !shapes
                .iter()
                .any(|shape| text_shape_position(&shape.shape, "the").is_some())
        );
        assert_eq!(app.tabs[0].commit_message, "User edited the draft\n");
    }

    #[test]
    fn legacy_encoding_previews_disable_partial_controls_and_preserve_whole_file_bytes() {
        let temp = TempRepository::new();
        temp.git(["config", "user.name", "Rust Git GUI Test"]);
        temp.git(["config", "user.email", "rust-git-gui@example.invalid"]);
        temp.git(["config", "commit.gpgsign", "false"]);
        temp.git(["config", "core.autocrlf", "false"]);
        temp.git(["config", "gui.textconv", "false"]);
        temp.git(["config", "gui.encoding", "UTF-8"]);
        temp.git(["commit", "--allow-empty", "-qm", "base"]);
        fs::write(
            temp.path.join(".git/info/attributes"),
            "*.txt encoding=windows-1252\n",
        )
        .unwrap();
        let path = "legacy [file].txt";
        fs::write(temp.path.join(path), b"caf\xe9\n").unwrap();
        let mut app = GitGuiApp::new(Repository::open(&temp.path).unwrap());
        finish_operation(&mut app.tabs[0]);
        app.tabs[0].commit_message = "keep draft".to_owned();
        let context = eframe::egui::Context::default();
        for staged in [false, true] {
            app.tabs[0].execute(Action::SelectFile {
                path: PathBuf::from(path),
                staged,
                index_status: if staged { 'A' } else { '?' },
            });
            wait_for_app_diff(&context, &mut app);
            assert!(app.tabs[0].diff.contains("+caf\u{e9}"));
            assert_eq!(app.tabs[0].diff_legacy_encoding, Some("windows-1252"));
            for _ in 0..3 {
                run_app_pointer_frame(&context, &mut app, None);
            }
            let labels = if staged {
                ["Unstage Hunk", "Unstage Line", "Revert Hunk", "Revert Line"]
            } else {
                ["Stage Hunk", "Stage Line", "Revert Hunk", "Revert Line"]
            };
            for label in labels {
                let shapes = run_app_pointer_frame(&context, &mut app, None);
                assert!(shapes.iter().any(|shape| {
                    text_shape_position(
                        &shape.shape,
                        "windows-1252 preview: stage or unstage the whole file.",
                    )
                    .is_some()
                }));
                let position = shapes
                    .iter()
                    .find_map(|shape| text_shape_position(&shape.shape, label))
                    .unwrap_or_else(|| panic!("missing {label}"));
                run_app_pointer_frame(&context, &mut app, Some(position));
                assert!(!app.tabs[0].operation_running(), "{label} must be disabled");
                assert!(app.tabs[0].confirmation.is_none());
            }
            let label = if staged { "Unstage" } else { "Stage" };
            let shapes = run_app_pointer_frame(&context, &mut app, None);
            let position = shapes
                .iter()
                .find_map(|shape| text_shape_position(&shape.shape, label))
                .unwrap();
            run_app_pointer_frame(&context, &mut app, Some(position));
            assert!(app.tabs[0].operation_running());
            finish_operation(&mut app.tabs[0]);
            assert_eq!(fs::read(temp.path.join(path)).unwrap(), b"caf\xe9\n");
            assert_eq!(app.tabs[0].commit_message, "keep draft");
        }
        app.tabs[0].execute(Action::SelectFile {
            path: PathBuf::from(path),
            staged: false,
            index_status: '?',
        });
        wait_for_app_diff(&context, &mut app);
        let shapes = run_app_pointer_frame(&context, &mut app, None);
        let position = shapes
            .iter()
            .find_map(|shape| text_shape_position(&shape.shape, "Encoding: Default"))
            .unwrap();
        run_app_pointer_frame(&context, &mut app, Some(position));
        let shapes = run_app_pointer_frame(&context, &mut app, None);
        let position = shapes
            .iter()
            .find_map(|shape| text_shape_position(&shape.shape, "UTF-8"))
            .unwrap();
        run_app_pointer_frame(&context, &mut app, Some(position));
        wait_for_app_diff(&context, &mut app);
        assert!(app.tabs[0].diff.contains("not valid UTF-8"));
        let shapes = run_app_pointer_frame(&context, &mut app, None);
        let position = shapes
            .iter()
            .find_map(|shape| text_shape_position(&shape.shape, "UTF-8"))
            .unwrap();
        run_app_pointer_frame(&context, &mut app, Some(position));
        let shapes = run_app_pointer_frame(&context, &mut app, None);
        let position = shapes
            .iter()
            .find_map(|shape| text_shape_position(&shape.shape, "windows-1252"))
            .unwrap();
        run_app_pointer_frame(&context, &mut app, Some(position));
        wait_for_app_diff(&context, &mut app);
        assert!(app.tabs[0].diff.contains("+caf\u{e9}"));
        assert_eq!(
            app.tabs[0]
                .file_encoding_overrides
                .get(Path::new(path))
                .unwrap(),
            "windows-1252"
        );
        let shapes = run_app_pointer_frame(&context, &mut app, None);
        let position = shapes
            .iter()
            .find_map(|shape| text_shape_position(&shape.shape, "windows-1252"))
            .unwrap();
        run_app_pointer_frame(&context, &mut app, Some(position));
        let shapes = run_app_pointer_frame(&context, &mut app, None);
        let position = shapes
            .iter()
            .find_map(|shape| text_shape_position(&shape.shape, "Default (Git/config)"))
            .unwrap();
        run_app_pointer_frame(&context, &mut app, Some(position));
        wait_for_app_diff(&context, &mut app);
        assert!(
            !app.tabs[0]
                .file_encoding_overrides
                .contains_key(Path::new(path))
        );
        fs::write(
            temp.path.join(".git/info/attributes"),
            "*.txt encoding=UTF-8\n",
        )
        .unwrap();
        fs::write(temp.path.join(path), "caf\u{e9}\n").unwrap();
        app.tabs[0].execute(Action::Refresh);
        finish_operation(&mut app.tabs[0]);
        app.tabs[0].execute(Action::SelectFile {
            path: PathBuf::from(path),
            staged: false,
            index_status: '?',
        });
        wait_for_app_diff(&context, &mut app);
        assert!(app.tabs[0].diff_legacy_encoding.is_none());
        for _ in 0..3 {
            run_app_pointer_frame(&context, &mut app, None);
        }
        let shapes = run_app_pointer_frame(&context, &mut app, None);
        let position = shapes
            .iter()
            .find_map(|shape| text_shape_position(&shape.shape, "Stage Hunk"))
            .unwrap();
        run_app_pointer_frame(&context, &mut app, Some(position));
        assert!(app.tabs[0].operation_running());
        finish_operation(&mut app.tabs[0]);
        assert!(app.tabs[0].repository.diff(path, false).unwrap().is_empty());
        assert_eq!(app.tabs[0].commit_message, "keep draft");
    }

    #[test]
    fn non_utf8_preview_errors_disable_partial_controls_but_keep_whole_file_actions_available() {
        let temp = TempRepository::new();
        temp.git(["config", "user.name", "Rust Git GUI Test"]);
        temp.git(["config", "user.email", "rust-git-gui@example.invalid"]);
        temp.git(["config", "commit.gpgsign", "false"]);
        temp.git(["config", "core.autocrlf", "false"]);
        temp.git(["config", "gui.textconv", "false"]);
        temp.git(["commit", "--allow-empty", "-qm", "base"]);
        let path = "legacy [file].txt";
        fs::write(temp.path.join(path), b"caf\xe9\n").unwrap();
        let mut app = GitGuiApp::new(Repository::open(&temp.path).unwrap());
        finish_operation(&mut app.tabs[0]);
        app.tabs[0].commit_message = "keep draft".to_owned();
        let context = eframe::egui::Context::default();
        for staged in [false, true] {
            app.tabs[0].execute(Action::SelectFile {
                path: PathBuf::from(path),
                staged,
                index_status: if staged { 'A' } else { '?' },
            });
            wait_for_app_diff(&context, &mut app);
            assert!(app.tabs[0].diff.contains("not valid UTF-8"));
            assert!(app.tabs[0].diff.contains("whole-file staging/unstaging"));
            assert!(!app.tabs[0].diff_uses_textconv);
            for _ in 0..3 {
                run_app_pointer_frame(&context, &mut app, None);
            }
            let labels = if staged {
                ["Unstage Hunk", "Unstage Line", "Revert Hunk", "Revert Line"]
            } else {
                ["Stage Hunk", "Stage Line", "Revert Hunk", "Revert Line"]
            };
            for label in labels {
                let shapes = run_app_pointer_frame(&context, &mut app, None);
                let position = shapes
                    .iter()
                    .find_map(|shape| text_shape_position(&shape.shape, label))
                    .unwrap_or_else(|| panic!("missing {label}"));
                run_app_pointer_frame(&context, &mut app, Some(position));
                assert!(!app.tabs[0].operation_running(), "{label} must be disabled");
                assert!(
                    app.tabs[0].confirmation.is_none(),
                    "{label} must not ask to apply lossy text"
                );
            }
            let shapes = run_app_pointer_frame(&context, &mut app, None);
            let label = if staged { "Unstage" } else { "Stage" };
            let position = shapes
                .iter()
                .find_map(|shape| text_shape_position(&shape.shape, label))
                .unwrap_or_else(|| panic!("missing {label}"));
            run_app_pointer_frame(&context, &mut app, Some(position));
            assert!(app.tabs[0].operation_running());
            finish_operation(&mut app.tabs[0]);
            assert_eq!(fs::read(temp.path.join(path)).unwrap(), b"caf\xe9\n");
            assert_eq!(app.tabs[0].commit_message, "keep draft");
            let statuses = app.tabs[0].repository.status().unwrap();
            let status = statuses
                .iter()
                .find(|status| status.path == Path::new(path))
                .unwrap();
            if staged {
                assert_eq!(status.index_status, '?');
            } else {
                assert!(status.is_staged() && !status.is_unstaged());
                assert!(app.tabs[0].repository.diff(path, false).unwrap().is_empty());
            }
        }
    }

    #[test]
    fn textconv_workers_label_previews_and_disable_partial_controls_until_conversion_is_disabled() {
        use eframe::egui;

        let temp = TempRepository::new();
        temp.git(["config", "user.name", "Rust Git GUI Test"]);
        temp.git(["config", "user.email", "rust-git-gui@example.invalid"]);
        temp.git(["config", "commit.gpgsign", "false"]);
        temp.git(["config", "core.autocrlf", "false"]);
        temp.git(["config", "gui.textconv", "true"]);
        temp.git(["config", "diff.preview.textconv", "sed s/raw/view/g"]);
        fs::write(temp.path.join(".gitattributes"), "*.conv diff=preview\n").unwrap();
        let path = "converted [file].conv";
        fs::write(temp.path.join(path), "raw old\n").unwrap();
        temp.git(["add", ".gitattributes", path]);
        temp.git(["commit", "-qm", "base"]);
        fs::write(temp.path.join(path), "raw new\n").unwrap();
        let mut app = GitGuiApp::new(Repository::open(&temp.path).unwrap());
        finish_operation(&mut app.tabs[0]);
        app.tabs[0].commit_message = "keep draft".to_owned();
        let context = egui::Context::default();
        let frame = |app: &mut GitGuiApp, click| run_app_pointer_frame(&context, app, click);
        let wait_for_diff = |app: &mut GitGuiApp| wait_for_app_diff(&context, app);
        for staged in [false, true] {
            if staged {
                app.tabs[0].repository.stage(path).unwrap();
                app.tabs[0].execute(Action::Refresh);
                finish_operation(&mut app.tabs[0]);
            }
            app.tabs[0].execute(Action::SelectFile {
                path: PathBuf::from(path),
                staged,
                index_status: if staged { 'M' } else { ' ' },
            });
            wait_for_diff(&mut app);
            assert!(app.tabs[0].diff.contains("+view new"));
            assert!(app.tabs[0].diff_uses_textconv);
            for _ in 0..3 {
                frame(&mut app, None);
            }
            let labels = if staged {
                ["Unstage Hunk", "Unstage Line", "Revert Hunk", "Revert Line"]
            } else {
                ["Stage Hunk", "Stage Line", "Revert Hunk", "Revert Line"]
            };
            for label in labels {
                let shapes = frame(&mut app, None);
                assert!(shapes.iter().any(|shape| {
                    text_shape_position(
                        &shape.shape,
                        "Text-converted preview: stage or unstage the whole file.",
                    )
                    .is_some()
                }));
                let position = shapes
                    .iter()
                    .find_map(|shape| text_shape_position(&shape.shape, label))
                    .unwrap_or_else(|| panic!("missing {label}"));
                frame(&mut app, Some(position));
                assert!(!app.tabs[0].operation_running(), "{label} must be disabled");
                assert!(
                    app.tabs[0].confirmation.is_none(),
                    "{label} must not ask to revert converted text"
                );
            }
        }
        app.tabs[0].repository.unstage(path).unwrap();
        temp.git(["config", "gui.textconv", "false"]);
        app.tabs[0].execute(Action::Refresh);
        finish_operation(&mut app.tabs[0]);
        app.tabs[0].execute(Action::SelectFile {
            path: PathBuf::from(path),
            staged: false,
            index_status: ' ',
        });
        wait_for_diff(&mut app);
        assert!(!app.tabs[0].diff_uses_textconv);
        assert!(app.tabs[0].diff.contains("+raw new"));
        for _ in 0..3 {
            frame(&mut app, None);
        }
        let shapes = frame(&mut app, None);
        let stage = shapes
            .iter()
            .find_map(|shape| text_shape_position(&shape.shape, "Stage Hunk"))
            .unwrap();
        frame(&mut app, Some(stage));
        assert!(app.tabs[0].operation_running());
        finish_operation(&mut app.tabs[0]);
        assert!(app.tabs[0].repository.diff(path, false).unwrap().is_empty());
        assert!(
            app.tabs[0]
                .repository
                .diff(path, true)
                .unwrap()
                .contains("+raw new")
        );
        assert_eq!(app.tabs[0].commit_message, "keep draft");
        temp.git(["config", "gui.textconv", "true"]);
        temp.git(["config", "diff.preview.textconv", "exit 37"]);
        app.tabs[0].execute(Action::SelectFile {
            path: PathBuf::from(path),
            staged: true,
            index_status: 'M',
        });
        wait_for_diff(&mut app);
        assert!(app.tabs[0].diff.contains("read diff"));
        assert!(!app.tabs[0].diff.contains("+raw new"));
        assert!(!app.tabs[0].diff_uses_textconv);
    }

    #[test]
    fn diff_workers_load_selected_files_and_commits() {
        let temp = TempRepository::new();
        temp.git(["config", "user.name", "Rust Git GUI Test"]);
        temp.git(["config", "user.email", "rust-git-gui@example.invalid"]);
        fs::write(temp.path.join("tracked.txt"), "original\n").unwrap();
        temp.git(["add", "tracked.txt"]);
        temp.git(["commit", "-qm", "initial"]);
        fs::write(temp.path.join("tracked.txt"), "changed\n").unwrap();
        let mut tab = RepoTab::new(Repository::open(&temp.path).unwrap());
        finish_operation(&mut tab);
        tab.execute(Action::SelectFile {
            path: PathBuf::from("tracked.txt"),
            index_status: ' ',
            staged: false,
        });
        assert_eq!(tab.diff, "Loading diff...");
        let file_diff = tab
            .diff_receiver
            .as_ref()
            .unwrap()
            .recv_timeout(Duration::from_secs(10))
            .unwrap()
            .unwrap();
        assert!(file_diff.text.contains("+changed"));
        assert!(!file_diff.uses_textconv);

        let commits = tab
            .commits_receiver
            .as_ref()
            .unwrap()
            .recv_timeout(Duration::from_secs(10))
            .unwrap()
            .unwrap();
        tab.execute(Action::SelectCommit(commits[0].hash.clone()));
        let commit_diff = tab
            .diff_receiver
            .as_ref()
            .unwrap()
            .recv_timeout(Duration::from_secs(10))
            .unwrap()
            .unwrap();
        assert!(commit_diff.text.contains("+original"));
    }

    #[test]
    fn diff_workers_discard_superseded_results_and_report_disconnects() {
        let temp = TempRepository::new();
        let mut tab = RepoTab::new(Repository::open(&temp.path).unwrap());
        let context = eframe::egui::Context::default();
        let (old_sender, old_receiver) = mpsc::channel();
        tab.diff_receiver = Some(old_receiver);
        tab.diff_uses_textconv = true;
        tab.diff_legacy_encoding = Some("windows-1252");
        tab.set_diff("new selection".to_owned());
        assert!(
            old_sender
                .send(Ok(super::DiffData {
                    text: "stale diff".to_owned(),
                    uses_textconv: true,
                    legacy_encoding: Some("windows-1252"),
                }))
                .is_err()
        );
        tab.poll_selected_diff(&context);
        assert_eq!(tab.diff, "new selection");
        assert!(!tab.diff_uses_textconv);
        assert!(tab.diff_legacy_encoding.is_none());

        let (sender, receiver) = mpsc::channel();
        tab.diff_receiver = Some(receiver);
        sender
            .send(Ok(super::DiffData {
                text: "current diff".to_owned(),
                uses_textconv: true,
                legacy_encoding: Some("windows-1252"),
            }))
            .unwrap();
        tab.poll_selected_diff(&context);
        assert_eq!(tab.diff, "current diff");
        assert!(tab.diff_uses_textconv);
        assert_eq!(tab.diff_legacy_encoding, Some("windows-1252"));
        assert!(tab.diff_receiver.is_none());

        let (sender, receiver) = mpsc::channel();
        tab.diff_receiver = Some(receiver);
        drop(sender);
        tab.poll_selected_diff(&context);
        assert_eq!(tab.diff, "Diff worker stopped before returning a result.");
        assert!(!tab.diff_uses_textconv);
        assert!(tab.diff_legacy_encoding.is_none());
    }

    #[test]
    fn repository_tab_lists_and_opens_linked_worktrees() {
        let main = TempRepository::new();
        main.git(["config", "user.name", "Rust Git GUI Test"]);
        main.git(["config", "user.email", "rust-git-gui@example.invalid"]);
        fs::write(main.path.join("tracked.txt"), "contents\n").unwrap();
        main.git(["add", "tracked.txt"]);
        main.git(["commit", "-qm", "initial"]);

        let linked_path = main
            .path
            .with_file_name(format!("linked worktree-{}", std::process::id()));
        let linked_path = linked_path.to_string_lossy().into_owned();
        main.git([
            "worktree",
            "add",
            "-q",
            "-b",
            "feature/linked",
            linked_path.as_str(),
        ]);

        let mut app = GitGuiApp::new(Repository::open(&main.path).unwrap());
        assert!(app.tabs[0].worktrees.is_empty());
        assert!(matches!(
            &app.tabs[0].worktrees_state,
            super::WorktreesState::Idle
        ));
        app.tabs[0].request_worktrees(eframe::egui::Context::default());
        let worktrees_result = app.tabs[0]
            .worktrees_receiver
            .as_ref()
            .unwrap()
            .recv_timeout(Duration::from_secs(5))
            .unwrap();
        app.tabs[0].apply_worktrees_result(worktrees_result);
        assert_eq!(app.tabs[0].worktrees.len(), 2);
        let linked_tab = app.add_repository_path(Path::new(&linked_path)).unwrap();
        assert_eq!(linked_tab, 1);
        finish_operation(&mut app.tabs[linked_tab]);
        assert_eq!(
            app.tabs[linked_tab].repository.head_label().unwrap(),
            "feature/linked"
        );
        assert!(app.tabs[linked_tab].worktrees.is_empty());
        // Windows cannot delete a directory while a worker's Git process is running in it.
        let linked = &app.tabs[linked_tab];
        let _ = linked
            .branches_receiver
            .as_ref()
            .map(|receiver| receiver.recv_timeout(Duration::from_secs(10)));
        let _ = linked
            .commits_receiver
            .as_ref()
            .map(|receiver| receiver.recv_timeout(Duration::from_secs(10)));

        main.git(["worktree", "remove", "--force", linked_path.as_str()]);
    }

    #[test]
    fn story_link_metadata_requires_a_recognized_ado_remote() {
        let temp = TempRepository::new();
        temp.git(["config", "user.name", "Rust Git GUI Test"]);
        temp.git(["config", "user.email", "rust-git-gui@example.invalid"]);
        fs::write(temp.path.join("tracked.txt"), "contents\n").unwrap();
        temp.git(["add", "tracked.txt"]);
        temp.git(["commit", "-qm", "initial"]);
        temp.git(["switch", "-q", "-c", "t/191750-fix"]);
        temp.git([
            "remote",
            "add",
            "origin",
            "https://github.com/example/repository.git",
        ]);

        let mut tab = RepoTab::new(Repository::open(&temp.path).unwrap());
        finish_operation(&mut tab);
        assert_eq!(tab.story_id.as_deref(), Some("191750"));
        assert_eq!(tab.ado_organization, None);

        temp.git([
            "remote",
            "set-url",
            "origin",
            "https://dev.azure.com/example-org/Project/_git/repository",
        ]);
        tab = RepoTab::new(Repository::open(&temp.path).unwrap());
        finish_operation(&mut tab);
        assert_eq!(tab.story_id.as_deref(), Some("191750"));
        assert_eq!(
            tab.ado_organization.as_deref(),
            Some("https://dev.azure.com/example-org")
        );
    }

    #[test]
    fn repository_grouping_tracks_worktree_families_and_separates_mode_state() {
        use super::{TabGroupKey, TabGrouping, group_tabs};
        use eframe::egui;

        let main = TempRepository::new();
        let other = TempRepository::new();
        main.git(["config", "user.name", "Rust Git GUI Test"]);
        main.git(["config", "user.email", "rust-git-gui@example.com"]);
        main.git([
            "-c",
            "commit.gpgsign=false",
            "commit",
            "--allow-empty",
            "-m",
            "initial",
        ]);
        let worktree = main.path.join("linked worktree");
        main.git([
            "worktree",
            "add",
            "-q",
            "-b",
            "t/123-test",
            worktree.to_str().unwrap(),
        ]);
        let same_name = other.path.join(main.path.file_name().unwrap());
        other.git(["init", "-q", same_name.to_str().unwrap()]);
        let mut tabs: Vec<_> = [&main.path, &same_name, &worktree]
            .into_iter()
            .map(|path| RepoTab::new(Repository::open(path).unwrap()))
            .collect();
        for (index, tab) in tabs.iter_mut().enumerate() {
            finish_operation(tab);
            tab.story_id = Some("123".to_owned());
            tab.commit_message = format!("draft {index}");
        }
        let repositories = group_tabs(&tabs, TabGrouping::Repository);
        assert_eq!(repositories.len(), 2);
        assert_eq!(repositories[0].indices, vec![0, 2]);
        assert_eq!(repositories[1].indices, vec![1]);
        assert_ne!(repositories[0].key, repositories[1].key);
        let repository_key = repositories[0].key.as_ref().unwrap();
        assert_eq!(
            repository_key.label(),
            repositories[1].key.as_ref().unwrap().label()
        );
        let stories = group_tabs(&tabs, TabGrouping::Story);
        assert_eq!(stories.len(), 1);
        assert_eq!(stories[0].indices, vec![0, 1, 2]);
        let individual = group_tabs(&tabs, TabGrouping::None);
        assert_eq!(individual.len(), 3);
        assert!(
            individual
                .iter()
                .all(|group| group.key.is_none() && group.indices.len() == 1)
        );

        fn draw(
            context: &egui::Context,
            tabs: &[RepoTab],
            mode: TabGrouping,
            active: usize,
            expand: Option<bool>,
            scroll: Option<f32>,
        ) -> f32 {
            let mut offset = 0.0;
            let mut output = context.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(800.0, 600.0),
                    )),
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        let mut area = egui::ScrollArea::horizontal()
                            .id_salt(("repository-tab-strip", mode))
                            .max_width(180.0);
                        if let Some(scroll) = scroll {
                            area = area.horizontal_scroll_offset(scroll);
                        }
                        offset = area
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    let mut tab_strip_action = super::TabStripAction::default();
                                    for group in group_tabs(tabs, mode) {
                                        if let Some(key) = group.key {
                                            super::show_tab_group(
                                                ui,
                                                &key,
                                                &group.indices,
                                                tabs,
                                                active,
                                                expand,
                                                &mut tab_strip_action,
                                            );
                                        } else {
                                            for index in group.indices {
                                                let tab = &tabs[index];
                                                super::repository_tab_button(
                                                    ui,
                                                    tab,
                                                    index == active,
                                                );
                                            }
                                        }
                                    }
                                });
                            })
                            .state
                            .clamped_offset()
                            .x;
                    });
                },
            );
            output.textures_delta.clear();
            offset
        }

        let context = egui::Context::default();
        let story_key = TabGroupKey::Story("123".to_owned());
        assert_eq!(
            draw(
                &context,
                &tabs,
                TabGrouping::Repository,
                2,
                Some(false),
                Some(80.0)
            ),
            80.0
        );
        assert!(!super::tab_group_state(&context, repository_key).is_open());
        assert_eq!(
            draw(&context, &tabs, TabGrouping::Story, 2, None, None),
            0.0
        );
        assert!(super::tab_group_state(&context, &story_key).is_open());
        draw(&context, &tabs, TabGrouping::Story, 2, Some(false), None);
        assert_eq!(draw(&context, &tabs, TabGrouping::None, 1, None, None), 0.0);
        assert_eq!(
            draw(&context, &tabs, TabGrouping::Repository, 1, None, None),
            80.0
        );
        assert!(!super::tab_group_state(&context, repository_key).is_open());
        let representative = context.data_mut(|data| {
            data.get_temp::<PathBuf>(egui::Id::unique((
                "tab-group-representative",
                repository_key,
            )))
        });
        assert_eq!(
            representative,
            Some(tabs[2].repository.root().to_path_buf())
        );
        draw(
            &context,
            &tabs,
            TabGrouping::Repository,
            1,
            Some(true),
            None,
        );
        assert!(super::tab_group_state(&context, repository_key).is_open());
        assert!(!super::tab_group_state(&context, &story_key).is_open());
        for (index, tab) in tabs.iter().enumerate() {
            assert_eq!(tab.commit_message, format!("draft {index}"));
        }
    }

    #[test]
    fn session_json_round_trips_and_replaces_active_repository() {
        let temp = TempRepository::new();
        let session_path = temp.path.join("settings").join("session.json");
        fs::create_dir_all(session_path.parent().unwrap()).unwrap();
        fs::write(
            &session_path,
            r#"{"version":1,"repositories":["C:\\Repos\\first","C:\\Repos\\second"],"active_repository":"C:\\Repos\\second"}"#,
        )
        .unwrap();
        let initial = SavedSession {
            version: 1,
            repositories: vec![
                "C:\\Repos\\first".to_owned(),
                "C:\\Repos\\second".to_owned(),
            ],
            active_repository: "C:\\Repos\\second".to_owned(),
            story_overrides: Vec::new(),
            group_by_story: false,
            tab_grouping: None,
            expanded_worktrees: Vec::new(),
            recent_repositories: Vec::new(),
        };
        assert_eq!(read_session_file(&session_path).unwrap(), Some(initial));

        let mut updated = SavedSession {
            version: 3,
            repositories: vec!["C:\\Repos\\first".to_owned()],
            active_repository: "C:\\Repos\\first".to_owned(),
            story_overrides: vec![StoryAssignment {
                repository: "C:\\Repos\\first".to_owned(),
                story_id: "191750".to_owned(),
            }],
            group_by_story: true,
            tab_grouping: None,
            expanded_worktrees: vec!["C:\\Repos\\first".to_owned()],
            recent_repositories: vec!["C:\\Repos\\second".to_owned()],
        };
        write_session_file(&session_path, &updated).unwrap();
        assert_eq!(
            read_session_file(&session_path).unwrap().as_ref(),
            Some(&updated)
        );

        updated.version = super::SESSION_VERSION;
        updated.repositories = vec![temp.path.to_string_lossy().into_owned()];
        updated.active_repository = updated.repositories[0].clone();
        for grouping in [
            super::TabGrouping::Repository,
            super::TabGrouping::Story,
            super::TabGrouping::None,
        ] {
            updated.tab_grouping = Some(grouping);
            write_session_file(&session_path, &updated).unwrap();
            assert_eq!(
                read_session_file(&session_path).unwrap().as_ref(),
                Some(&updated)
            );
            let mut app = GitGuiApp::from_startup_paths(
                Vec::new(),
                temp.path.clone(),
                Some(session_path.clone()),
                Ok(super::GlobalOptions::default()),
            )
            .unwrap();
            finish_operation(&mut app.tabs[0]);
            assert_eq!(
                app.tab_grouping, grouping,
                "explicit modes override the legacy bool"
            );
            let saved = read_session_file(&session_path).unwrap().unwrap();
            assert_eq!(saved.tab_grouping, Some(grouping));
            assert_eq!(saved.group_by_story, grouping == super::TabGrouping::Story);
        }
    }

    #[test]
    fn startup_restores_active_tab_skips_stale_roots_and_honors_cli_paths() {
        let first = TempRepository::new();
        let second = TempRepository::new();
        let settings = TempRepository::new();
        let session_path = settings.path.join("settings").join("session.json");
        let first_root = Repository::open(&first.path)
            .unwrap()
            .root()
            .to_string_lossy()
            .into_owned();
        let second_root = Repository::open(&second.path)
            .unwrap()
            .root()
            .to_string_lossy()
            .into_owned();
        let session = SavedSession {
            version: 3,
            repositories: vec![
                first.path.to_string_lossy().into_owned(),
                second.path.to_string_lossy().into_owned(),
            ],
            active_repository: second.path.to_string_lossy().into_owned(),
            story_overrides: vec![StoryAssignment {
                repository: first_root.clone(),
                story_id: "191750".to_owned(),
            }],
            group_by_story: true,
            tab_grouping: None,
            expanded_worktrees: vec![first_root.clone()],
            recent_repositories: Vec::new(),
        };
        write_session_file(&session_path, &session).unwrap();

        let restored = GitGuiApp::from_startup_paths(
            Vec::new(),
            first.path.clone(),
            Some(session_path.clone()),
            Ok(super::GlobalOptions::default()),
        )
        .unwrap();
        assert_eq!(restored.tabs.len(), 2);
        assert_eq!(restored.active_tab, 1);
        assert_eq!(restored.tabs[1].repository.root(), second.path);
        assert_eq!(restored.tabs[0].story_override.as_deref(), Some("191750"));
        assert!(restored.tabs[0].worktrees_expanded);
        assert!(!restored.tabs[1].worktrees_expanded);
        assert_eq!(restored.tab_grouping, super::TabGrouping::Story);

        let command_line = GitGuiApp::from_startup_paths(
            vec![first.path.clone()],
            second.path.clone(),
            Some(session_path.clone()),
            Ok(super::GlobalOptions::default()),
        )
        .unwrap();
        assert_eq!(command_line.tabs.len(), 1);
        assert_eq!(command_line.tabs[0].repository.root(), first.path);
        assert_eq!(command_line.tabs[0].story_override, None);
        assert!(!command_line.tabs[0].worktrees_expanded);
        assert_eq!(command_line.tab_grouping, super::TabGrouping::Repository);

        let stale_session = SavedSession {
            version: 3,
            repositories: vec![
                settings
                    .path
                    .join("missing-repository")
                    .to_string_lossy()
                    .into_owned(),
                second.path.to_string_lossy().into_owned(),
            ],
            active_repository: second.path.to_string_lossy().into_owned(),
            story_overrides: vec![
                StoryAssignment {
                    repository: settings
                        .path
                        .join("missing-repository")
                        .to_string_lossy()
                        .into_owned(),
                    story_id: "1".to_owned(),
                },
                StoryAssignment {
                    repository: second_root.clone(),
                    story_id: "192583".to_owned(),
                },
            ],
            group_by_story: false,
            tab_grouping: None,
            expanded_worktrees: vec![second_root.clone()],
            recent_repositories: Vec::new(),
        };
        write_session_file(&session_path, &stale_session).unwrap();
        let stale_restored = GitGuiApp::from_startup_paths(
            Vec::new(),
            first.path.clone(),
            Some(session_path),
            Ok(super::GlobalOptions::default()),
        )
        .unwrap();
        assert_eq!(stale_restored.tab_grouping, super::TabGrouping::None);
        assert_eq!(stale_restored.tabs.len(), 1);
        assert_eq!(stale_restored.active_tab, 0);
        assert_eq!(stale_restored.tabs[0].repository.root(), second.path);
        assert_eq!(
            stale_restored.tabs[0].story_override.as_deref(),
            Some("192583")
        );
        assert!(stale_restored.tabs[0].worktrees_expanded);
        assert!(stale_restored.open_error.contains("missing-repository"));
    }

    #[test]
    fn chooser_opens_multiple_repositories_and_preserves_errors_and_recents() {
        let first = TempRepository::new();
        let second = TempRepository::new();
        let settings = TempRepository::new();
        let missing = settings.path.join("missing");
        let session_path = settings.path.join("settings").join("session.json");
        let saved = SavedSession {
            version: 3,
            repositories: vec![missing.to_string_lossy().into_owned()],
            active_repository: missing.to_string_lossy().into_owned(),
            story_overrides: Vec::new(),
            group_by_story: false,
            tab_grouping: None,
            expanded_worktrees: Vec::new(),
            recent_repositories: vec![first.path.to_string_lossy().into_owned()],
        };
        write_session_file(&session_path, &saved).unwrap();
        let mut app = GitGuiApp::from_startup_paths(
            Vec::new(),
            missing.clone(),
            Some(session_path.clone()),
            Ok(super::GlobalOptions::default()),
        )
        .unwrap();
        assert!(app.tabs.is_empty());
        assert!(app.chooser.is_some());
        assert_eq!(read_session_file(&session_path).unwrap(), Some(saved));
        let context = eframe::egui::Context::default();
        let mut output = context.run_ui(eframe::egui::RawInput::default(), |ui| app.ui(ui));
        output.textures_delta.clear();

        app.apply_chosen_repositories(vec![
            (first.path.clone(), Repository::open(&first.path)),
            (missing.clone(), Repository::open(&missing)),
            (second.path.clone(), Repository::open(&second.path)),
            (first.path.clone(), Repository::open(&first.path)),
        ]);
        assert_eq!(app.tabs.len(), 2);
        assert_eq!(app.active_tab, 0);
        assert_eq!(app.tabs[0].repository.root(), first.path);
        assert!(app.chooser.as_ref().unwrap().error.contains("missing"));
        let persisted = read_session_file(&session_path).unwrap().unwrap();
        assert_eq!(persisted.repositories.len(), 2);
        assert!(
            persisted
                .recent_repositories
                .iter()
                .any(|path| super::same_recent_path(path, &second.path.to_string_lossy()))
        );

        app.active_tab = 1;
        app.close_active_tab();
        assert_eq!(app.tabs.len(), 1);
        assert!(
            read_session_file(&session_path)
                .unwrap()
                .unwrap()
                .recent_repositories
                .iter()
                .any(|path| super::same_recent_path(path, &second.path.to_string_lossy()))
        );
        app.apply_chosen_repositories(vec![(second.path.clone(), Repository::open(&second.path))]);
        assert!(app.chooser.is_none());
        assert_eq!(app.tabs.len(), 2);
        assert_eq!(app.active_tab, 1);
    }

    #[test]
    fn chooser_deduplicates_session_and_git_recent_paths() {
        let merged = super::merge_recent_repositories(
            &["one".to_owned(), "two".to_owned()],
            &["two".to_owned(), "three".to_owned(), String::new()],
        );
        assert_eq!(merged, ["one", "two", "three"]);
        assert_eq!(
            super::limit_recent_repositories(merged.clone(), 2),
            ["two", "three"]
        );
        assert_eq!(
            super::limit_recent_repositories(merged.clone(), 0),
            Vec::<String>::new()
        );
        let mut recent = merged;
        super::remember_recent_repository(&mut recent, "two".to_owned(), 2);
        assert_eq!(recent, ["three", "two"]);
        #[cfg(windows)]
        assert!(super::same_recent_path(
            "C:\\Repos\\Example",
            "c:/repos/example"
        ));
    }

    #[test]
    fn recent_repository_limit_validates_git_config_values() {
        assert_eq!(super::parse_recent_repository_limit("0").unwrap(), 0);
        assert_eq!(super::parse_recent_repository_limit("10").unwrap(), 10);
        assert_eq!(super::parse_recent_repository_limit("100").unwrap(), 100);
        assert!(super::parse_recent_repository_limit("-1").is_err());
        assert!(super::parse_recent_repository_limit("101").is_err());
        assert!(super::parse_recent_repository_limit("unlimited").is_err());
    }

    #[test]
    fn restore_tabs_setting_accepts_only_normalized_git_boolean_values() {
        assert!(super::parse_config_bool("gui.restoretabs", "true").unwrap());
        assert!(!super::parse_config_bool("gui.restoretabs", "false").unwrap());
        assert!(super::parse_config_bool("gui.displayuntracked", "yes").is_err());
        assert!(super::parse_config_bool("gui.restoretabs", "").is_err());
    }

    #[test]
    fn stage_untracked_policy_accepts_git_gui_values() {
        assert!(matches!(
            super::parse_stage_untracked_policy("yes").unwrap(),
            super::StageUntrackedPolicy::Yes
        ));
        assert!(matches!(
            super::parse_stage_untracked_policy("NO").unwrap(),
            super::StageUntrackedPolicy::No
        ));
        assert!(matches!(
            super::parse_stage_untracked_policy("ask").unwrap(),
            super::StageUntrackedPolicy::Ask
        ));
        assert!(super::parse_stage_untracked_policy("sometimes").is_err());
    }

    #[test]
    fn diff_context_setting_accepts_values_from_zero_to_ninety_nine() {
        assert_eq!(super::parse_diff_context_lines("0").unwrap(), 0);
        assert_eq!(super::parse_diff_context_lines("3").unwrap(), 3);
        assert_eq!(super::parse_diff_context_lines("99").unwrap(), 99);
        assert!(super::parse_diff_context_lines("-1").is_err());
        assert!(super::parse_diff_context_lines("100").is_err());
    }

    #[test]
    fn spelling_dictionary_config_reads_utf8_and_treats_missing_as_default() {
        let repository = TempRepository::new();
        repository.git(["config", "gui.spellingdictionary", "en_US"]);
        let read = || {
            background_command("git")
                .args(["config", "--null", "--get", "gui.spellingdictionary"])
                .current_dir(&repository.path)
                .output()
                .unwrap()
        };
        assert_eq!(
            super::parse_spelling_dictionary_output(read()).unwrap(),
            "en_US"
        );
        repository.git(["config", "--unset", "gui.spellingdictionary"]);
        assert_eq!(super::parse_spelling_dictionary_output(read()).unwrap(), "");
    }

    #[test]
    fn repository_spelling_dictionary_can_be_set_and_cleared_to_inherit() {
        let repository = TempRepository::new();
        assert_eq!(
            super::read_repository_spelling_dictionary(&repository.path).unwrap(),
            ""
        );
        super::write_repository_spelling_dictionary(&repository.path, "en_US").unwrap();
        assert_eq!(
            super::read_repository_spelling_dictionary(&repository.path).unwrap(),
            "en_US"
        );
        super::write_repository_spelling_dictionary(&repository.path, "").unwrap();
        super::write_repository_spelling_dictionary(&repository.path, "").unwrap();
        assert_eq!(
            super::read_repository_spelling_dictionary(&repository.path).unwrap(),
            ""
        );
    }

    #[test]
    fn repository_merge_tool_can_be_set_and_cleared_to_inherit() {
        let repository = TempRepository::new();
        assert_eq!(
            super::read_merge_tool(Some(&repository.path), false).unwrap(),
            ""
        );
        super::write_merge_tool(Some(&repository.path), "vscode").unwrap();
        assert_eq!(
            super::read_merge_tool(Some(&repository.path), false).unwrap(),
            "vscode"
        );
        super::write_merge_tool(Some(&repository.path), "").unwrap();
        super::write_merge_tool(Some(&repository.path), "").unwrap();
        assert_eq!(
            super::read_merge_tool(Some(&repository.path), false).unwrap(),
            ""
        );
    }

    #[test]
    fn repository_diff_options_can_be_set_and_cleared_to_inherit() {
        let repository = TempRepository::new();
        super::write_scoped_string_setting(
            Some(&repository.path),
            "gui.diffopts",
            "--word-diff=porcelain",
        )
        .unwrap();
        assert_eq!(
            super::read_scoped_string_setting(&repository.path, "gui.diffopts").unwrap(),
            "--word-diff=porcelain"
        );
        super::write_scoped_string_setting(Some(&repository.path), "gui.diffopts", "").unwrap();
        super::write_scoped_string_setting(Some(&repository.path), "gui.diffopts", "").unwrap();
        assert_eq!(
            super::read_scoped_string_setting(&repository.path, "gui.diffopts").unwrap(),
            ""
        );
    }

    #[test]
    fn repository_identity_can_be_set_and_cleared_to_inherit() {
        let repository = TempRepository::new();
        super::write_scoped_string_setting(Some(&repository.path), "user.name", "Local User")
            .unwrap();
        super::write_scoped_string_setting(
            Some(&repository.path),
            "user.email",
            "local@example.invalid",
        )
        .unwrap();
        assert_eq!(
            super::read_scoped_string_setting(&repository.path, "user.name").unwrap(),
            "Local User"
        );
        assert_eq!(
            super::read_scoped_string_setting(&repository.path, "user.email").unwrap(),
            "local@example.invalid"
        );
        super::write_scoped_string_setting(Some(&repository.path), "user.name", "").unwrap();
        super::write_scoped_string_setting(Some(&repository.path), "user.email", "").unwrap();
        assert_eq!(
            super::read_scoped_string_setting(&repository.path, "user.name").unwrap(),
            ""
        );
        assert_eq!(
            super::read_scoped_string_setting(&repository.path, "user.email").unwrap(),
            ""
        );
    }

    #[test]
    fn repository_options_round_trip_and_clear_matching_global_values() {
        let repository = TempRepository::new();
        repository.git(["config", "gui.displayuntracked", "false"]);
        repository.git(["config", "gui.autosizefilelists", "false"]);
        repository.git(["config", "gui.stageuntracked", "no"]);
        repository.git(["config", "gui.diffcontext", "11"]);
        repository.git(["config", "gui.tabsize", "4"]);
        repository.git(["config", "merge.summary", "true"]);
        repository.git(["config", "merge.verbosity", "5"]);
        repository.git(["config", "merge.diffstat", "false"]);

        let global = super::GlobalOptions::default();
        let mut repository_options =
            super::read_repository_options(&repository.path, &global).unwrap();
        assert!(!repository_options.show_untracked);
        assert!(!repository_options.autosize_file_lists);
        assert_eq!(
            repository_options.stage_untracked,
            super::StageUntrackedPolicy::No
        );
        assert_eq!(repository_options.diff_context_lines, 11);
        assert_eq!(repository_options.tab_size, 4);
        assert!(repository_options.merge_summary);
        assert_eq!(repository_options.merge_verbosity, 5);
        assert!(!repository_options.merge_diffstat);

        repository_options.show_untracked = global.show_untracked;
        repository_options.autosize_file_lists = global.autosize_file_lists;
        repository_options.stage_untracked = global.stage_untracked;
        repository_options.diff_context_lines = global.diff_context_lines;
        repository_options.tab_size = global.tab_size;
        repository_options.merge_summary = global.merge_summary;
        repository_options.merge_verbosity = global.merge_verbosity;
        repository_options.merge_diffstat = global.merge_diffstat;
        super::write_repository_options(&repository.path, &global, &repository_options).unwrap();

        for key in [
            "gui.displayuntracked",
            "gui.autosizefilelists",
            "gui.stageuntracked",
            "gui.diffcontext",
            "gui.tabsize",
            "merge.summary",
            "merge.verbosity",
            "merge.diffstat",
        ] {
            assert_eq!(
                super::read_scoped_string_setting(&repository.path, key).unwrap(),
                "",
                "{key} should inherit after matching the global value"
            );
        }
    }

    #[test]
    fn options_dialog_shows_active_repository_dictionary_override() {
        let repository = TempRepository::new();
        let mut app = GitGuiApp::new(Repository::open(&repository.path).unwrap());
        app.options = Some(super::OptionsDialog {
            max_recent_repositories: Some(10),
            restore_tabs: Some(true),
            show_untracked: Some(true),
            autosize_file_lists: Some(true),
            stage_untracked: Some(super::StageUntrackedPolicy::Ask),
            diff_context_lines: Some(3),
            diff_whole_file: Some(false),
            textconv_enabled: Some(true),
            warn_detached_commit: Some(true),
            prune_during_fetch: Some(false),
            match_tracking_branch: Some(false),
            trust_modification_time: Some(false),
            fast_copy_blame: Some(false),
            copy_blame_threshold: Some(40),
            blame_history_context: Some(7),
            tab_size: Some(8),
            merge_summary: Some(false),
            merge_verbosity: Some(2),
            merge_diffstat: Some(true),
            merge_tool: Some(String::new()),
            diff_options: Some(String::new()),
            commit_message_width: Some(75),
            new_branch_template: Some(String::new()),
            browser_command: Some(String::new()),
            user_name: Some("Rust User".to_owned()),
            user_email: Some("rust@example.invalid".to_owned()),
            spelling_dictionary: Some(String::new()),
            ui_font: Some(super::ConfiguredFont::ui_default()),
            diff_font: Some(super::ConfiguredFont::diff_default()),
            repository_root: Some(repository.path.clone()),
            repository_options: Some(super::RepositoryOptions {
                show_untracked: true,
                autosize_file_lists: true,
                stage_untracked: super::StageUntrackedPolicy::Ask,
                diff_context_lines: 3,
                diff_whole_file: false,
                textconv_enabled: true,
                warn_detached_commit: true,
                prune_during_fetch: false,
                match_tracking_branch: false,
                trust_modification_time: false,
                fast_copy_blame: false,
                copy_blame_threshold: 40,
                blame_history_context: 7,
                tab_size: 8,
                merge_summary: false,
                merge_verbosity: 2,
                merge_diffstat: true,
            }),
            repository_spelling_dictionary: Some("en_US".to_owned()),
            repository_merge_tool: Some("vscode".to_owned()),
            repository_diff_options: Some("--word-diff".to_owned()),
            repository_new_branch_template: Some("feature/".to_owned()),
            repository_browser_command: Some(String::new()),
            repository_user_name: Some("Repository User".to_owned()),
            repository_user_email: Some("repo@example.invalid".to_owned()),
            receiver: None,
            saving: false,
            error: String::new(),
        });
        let context = eframe::egui::Context::default();
        let mut shapes = Vec::new();
        for _ in 0..4 {
            let mut output = context.run_ui(
                eframe::egui::RawInput {
                    screen_rect: Some(eframe::egui::Rect::from_min_size(
                        eframe::egui::Pos2::ZERO,
                        eframe::egui::vec2(1440.0, 900.0),
                    )),
                    ..Default::default()
                },
                |ui| app.show_options(ui.ctx()),
            );
            shapes = output.shapes;
            output.textures_delta.clear();
        }
        let top_shapes = shapes;
        let mut bottom_shapes = Vec::new();
        for events in [
            vec![
                eframe::egui::Event::PointerMoved(eframe::egui::pos2(600.0, 400.0)),
                eframe::egui::Event::MouseWheel {
                    unit: eframe::egui::MouseWheelUnit::Point,
                    delta: eframe::egui::vec2(0.0, -2000.0),
                    phase: eframe::egui::TouchPhase::Move,
                    source: eframe::egui::MouseWheelSource::Wheel,
                    modifiers: eframe::egui::Modifiers::NONE,
                },
            ],
            Vec::new(),
        ] {
            let mut output = context.run_ui(
                eframe::egui::RawInput {
                    screen_rect: Some(eframe::egui::Rect::from_min_size(
                        eframe::egui::Pos2::ZERO,
                        eframe::egui::vec2(1440.0, 900.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| app.show_options(ui.ctx()),
            );
            bottom_shapes = output.shapes;
            output.textures_delta.clear();
        }
        let shapes: Vec<_> = top_shapes.iter().chain(bottom_shapes.iter()).collect();
        let global_position = shapes
            .iter()
            .find_map(|shape| text_shape_position(&shape.shape, "Global (All Repositories)"))
            .expect("global options heading should be rendered");
        let repository_position = shapes
            .iter()
            .find_map(|shape| text_shape_position(&shape.shape, "Repository"))
            .expect("repository options heading should be rendered");
        assert!(
            repository_position.x > global_position.x + 300.0,
            "repository options should be in the right-hand column"
        );
        assert!(
            shapes
                .iter()
                .any(|shape| text_shape_position(&shape.shape, "Repository dictionary").is_some())
        );
        assert!(
            shapes.iter().any(|shape| {
                text_shape_position(
                    &shape.shape,
                    "Values matching Global remove the repository override.",
                )
                .is_some()
            }),
            "repository inheritance guidance should be visible"
        );
        assert!(shapes.iter().any(|shape| {
            text_shape_position(&shape.shape, "Use textconv for diffs and blames").is_some()
        }));
        assert!(shapes.iter().any(|shape| {
            text_shape_position(&shape.shape, "Always show entire file in diff").is_some()
        }));
        assert!(
            shapes.iter().any(|shape| {
                text_shape_position(&shape.shape, "Autosize file lists").is_some()
            })
        );
        assert!(shapes.iter().any(|shape| {
            text_shape_position(&shape.shape, "Warn before committing on a detached HEAD").is_some()
        }));
        assert!(shapes.iter().any(|shape| {
            text_shape_position(&shape.shape, "Prune tracking branches during fetch").is_some()
        }));
        assert!(shapes.iter().any(|shape| {
            text_shape_position(
                &shape.shape,
                "Match tracking branch names when creating branches",
            )
            .is_some()
        }));
        assert!(
            shapes
                .iter()
                .any(|shape| text_shape_position(&shape.shape, "Tab spacing").is_some())
        );
        for label in [
            "Summarize merge commits",
            "Show diffstat after merge",
            "Merge verbosity",
        ] {
            assert!(
                shapes
                    .iter()
                    .any(|shape| text_shape_position(&shape.shape, label).is_some()),
                "{label} should be rendered"
            );
        }
        assert!(shapes.iter().any(|shape| {
            text_shape_position(&shape.shape, "Trust file modification timestamps").is_some()
        }));
        assert!(shapes.iter().any(|shape| {
            text_shape_position(&shape.shape, "Blame copy detection only on changed files")
                .is_some()
        }));
        assert!(
            shapes
                .iter()
                .any(|shape| text_shape_position(&shape.shape, "en_US").is_some())
        );
        assert!(
            shapes
                .iter()
                .any(|shape| text_shape_position(&shape.shape, "Repository merge tool").is_some())
        );
        for label in ["Main font", "Diff / Console font"] {
            assert!(
                shapes
                    .iter()
                    .any(|shape| text_shape_position(&shape.shape, label).is_some()),
                "{label} should be rendered"
            );
        }
        assert!(
            shapes
                .iter()
                .any(|shape| text_shape_position(&shape.shape, "Restore Defaults").is_some())
        );
        assert!(
            shapes
                .iter()
                .any(|shape| text_shape_position(&shape.shape, "Save").is_some())
        );
        assert!(
            shapes
                .iter()
                .any(|shape| text_shape_position(&shape.shape, "Cancel").is_some())
        );

        let mut narrow_shapes = Vec::new();
        let mut narrow_top_shapes = Vec::new();
        let narrow_context = eframe::egui::Context::default();
        for events in [Vec::new(), Vec::new(), Vec::new()] {
            let mut output = narrow_context.run_ui(
                eframe::egui::RawInput {
                    screen_rect: Some(eframe::egui::Rect::from_min_size(
                        eframe::egui::Pos2::ZERO,
                        eframe::egui::vec2(760.0, 900.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| app.show_options(ui.ctx()),
            );
            narrow_top_shapes = output.shapes;
            output.textures_delta.clear();
        }
        for events in [
            vec![
                eframe::egui::Event::PointerMoved(eframe::egui::pos2(400.0, 400.0)),
                eframe::egui::Event::MouseWheel {
                    unit: eframe::egui::MouseWheelUnit::Point,
                    delta: eframe::egui::vec2(0.0, -5000.0),
                    phase: eframe::egui::TouchPhase::Move,
                    source: eframe::egui::MouseWheelSource::Wheel,
                    modifiers: eframe::egui::Modifiers::NONE,
                },
            ],
            Vec::new(),
        ] {
            let mut output = narrow_context.run_ui(
                eframe::egui::RawInput {
                    screen_rect: Some(eframe::egui::Rect::from_min_size(
                        eframe::egui::Pos2::ZERO,
                        eframe::egui::vec2(760.0, 900.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| app.show_options(ui.ctx()),
            );
            narrow_shapes = output.shapes;
            output.textures_delta.clear();
        }
        let narrow_global = narrow_top_shapes
            .iter()
            .find_map(|shape| text_shape_position(&shape.shape, "Global (All Repositories)"))
            .expect("global heading should remain visible in narrow Options");
        let narrow_repository = narrow_shapes
            .iter()
            .find_map(|shape| text_shape_position(&shape.shape, "Repository dictionary"))
            .expect("repository heading should remain visible in narrow Options");
        assert!(
            (narrow_repository.x - narrow_global.x).abs() < 100.0,
            "narrow Options should stack panes instead of clipping the second column: global={narrow_global:?}, repository={narrow_repository:?}"
        );
    }

    #[test]
    fn options_restore_defaults_resets_global_and_repository_edits() {
        let mut dialog = super::OptionsDialog {
            max_recent_repositories: Some(25),
            restore_tabs: Some(false),
            show_untracked: Some(false),
            autosize_file_lists: Some(false),
            stage_untracked: Some(super::StageUntrackedPolicy::No),
            diff_context_lines: Some(20),
            diff_whole_file: Some(true),
            textconv_enabled: Some(false),
            warn_detached_commit: Some(false),
            prune_during_fetch: Some(true),
            match_tracking_branch: Some(true),
            trust_modification_time: Some(true),
            fast_copy_blame: Some(true),
            copy_blame_threshold: Some(100),
            blame_history_context: Some(14),
            tab_size: Some(4),
            merge_summary: Some(true),
            merge_verbosity: Some(5),
            merge_diffstat: Some(false),
            merge_tool: Some("meld".to_owned()),
            diff_options: Some("--word-diff".to_owned()),
            commit_message_width: Some(80),
            new_branch_template: Some("feature/".to_owned()),
            browser_command: Some("firefox".to_owned()),
            user_name: Some("User".to_owned()),
            user_email: Some("user@example.invalid".to_owned()),
            spelling_dictionary: Some("en_US".to_owned()),
            ui_font: Some(super::ConfiguredFont::ui_default()),
            diff_font: Some(super::ConfiguredFont::diff_default()),
            repository_root: None,
            repository_options: None,
            repository_spelling_dictionary: Some("en_US".to_owned()),
            repository_merge_tool: Some("vscode".to_owned()),
            repository_diff_options: Some("--word-diff".to_owned()),
            repository_new_branch_template: Some("local/".to_owned()),
            repository_browser_command: Some("msedge".to_owned()),
            repository_user_name: Some("Local User".to_owned()),
            repository_user_email: Some("local@example.invalid".to_owned()),
            receiver: None,
            saving: false,
            error: "previous error".to_owned(),
        };

        super::restore_options_defaults(&mut dialog);

        let defaults = super::GlobalOptions::default();
        assert_eq!(
            dialog.max_recent_repositories,
            Some(defaults.max_recent_repositories)
        );
        assert_eq!(dialog.show_untracked, Some(defaults.show_untracked));
        assert_eq!(
            dialog.autosize_file_lists,
            Some(defaults.autosize_file_lists)
        );
        assert_eq!(dialog.diff_context_lines, Some(defaults.diff_context_lines));
        assert_eq!(
            dialog.merge_tool.as_deref(),
            Some(defaults.merge_tool.as_str())
        );
        assert_eq!(dialog.repository_merge_tool.as_deref(), Some(""));
        assert_eq!(dialog.repository_user_email.as_deref(), Some(""));
        assert_eq!(dialog.ui_font, Some(defaults.ui_font));
        assert_eq!(dialog.diff_font, Some(defaults.diff_font));
        assert!(dialog.error.is_empty());
    }

    #[test]
    fn options_snapshot_requires_loaded_values_and_preserves_edits() {
        let mut dialog = super::OptionsDialog {
            max_recent_repositories: Some(27),
            restore_tabs: Some(false),
            show_untracked: Some(false),
            autosize_file_lists: Some(false),
            stage_untracked: Some(super::StageUntrackedPolicy::Yes),
            diff_context_lines: Some(12),
            diff_whole_file: Some(true),
            textconv_enabled: Some(false),
            warn_detached_commit: Some(false),
            prune_during_fetch: Some(true),
            match_tracking_branch: Some(true),
            trust_modification_time: Some(true),
            fast_copy_blame: Some(true),
            copy_blame_threshold: Some(90),
            blame_history_context: Some(30),
            tab_size: Some(4),
            merge_summary: Some(true),
            merge_verbosity: Some(5),
            merge_diffstat: Some(false),
            merge_tool: Some("meld".to_owned()),
            diff_options: Some("--word-diff".to_owned()),
            commit_message_width: Some(72),
            new_branch_template: Some("topic/".to_owned()),
            browser_command: Some("msedge".to_owned()),
            user_name: Some("User".to_owned()),
            user_email: Some("user@example.invalid".to_owned()),
            spelling_dictionary: Some("en_US".to_owned()),
            ui_font: Some(super::ConfiguredFont::ui_default()),
            diff_font: Some(super::ConfiguredFont::diff_default()),
            repository_root: None,
            repository_options: None,
            repository_spelling_dictionary: None,
            repository_merge_tool: None,
            repository_diff_options: None,
            repository_new_branch_template: None,
            repository_browser_command: None,
            repository_user_name: None,
            repository_user_email: None,
            receiver: None,
            saving: false,
            error: String::new(),
        };

        let snapshot = super::snapshot_options(&dialog).expect("all options are loaded");
        assert_eq!(snapshot.max_recent_repositories, 27);
        assert_eq!(snapshot.stage_untracked, super::StageUntrackedPolicy::Yes);
        assert_eq!(snapshot.merge_tool, "meld");

        dialog.user_email = None;
        assert!(super::snapshot_options(&dialog).is_none());
    }

    #[test]
    fn options_dialog_escape_closes_without_saving() {
        let mut app = GitGuiApp::empty(None);
        app.options = Some(super::OptionsDialog {
            max_recent_repositories: Some(10),
            restore_tabs: Some(true),
            show_untracked: Some(true),
            autosize_file_lists: Some(true),
            stage_untracked: Some(super::StageUntrackedPolicy::Ask),
            diff_context_lines: Some(3),
            diff_whole_file: Some(false),
            textconv_enabled: Some(true),
            warn_detached_commit: Some(true),
            prune_during_fetch: Some(false),
            match_tracking_branch: Some(false),
            trust_modification_time: Some(false),
            fast_copy_blame: Some(false),
            copy_blame_threshold: Some(40),
            blame_history_context: Some(7),
            tab_size: Some(8),
            merge_summary: Some(false),
            merge_verbosity: Some(2),
            merge_diffstat: Some(true),
            merge_tool: Some(String::new()),
            diff_options: Some(String::new()),
            commit_message_width: Some(75),
            new_branch_template: Some(String::new()),
            browser_command: Some(String::new()),
            user_name: Some(String::new()),
            user_email: Some(String::new()),
            spelling_dictionary: Some(String::new()),
            ui_font: Some(super::ConfiguredFont::ui_default()),
            diff_font: Some(super::ConfiguredFont::diff_default()),
            repository_root: None,
            repository_options: None,
            repository_spelling_dictionary: None,
            repository_merge_tool: None,
            repository_diff_options: None,
            repository_new_branch_template: None,
            repository_browser_command: None,
            repository_user_name: None,
            repository_user_email: None,
            receiver: None,
            saving: false,
            error: String::new(),
        });
        let context = eframe::egui::Context::default();
        let mut output = context.run_ui(
            eframe::egui::RawInput {
                screen_rect: Some(eframe::egui::Rect::from_min_size(
                    eframe::egui::Pos2::ZERO,
                    eframe::egui::vec2(1000.0, 800.0),
                )),
                events: vec![eframe::egui::Event::Key {
                    key: eframe::egui::Key::Escape,
                    physical_key: Some(eframe::egui::Key::Escape),
                    pressed: true,
                    repeat: false,
                    modifiers: eframe::egui::Modifiers::NONE,
                }],
                ..Default::default()
            },
            |ui| app.show_options(ui.ctx()),
        );
        output.textures_delta.clear();

        assert!(app.options.is_none());
    }

    #[test]
    fn repository_tab_loads_file_list_autosize_preference() {
        let repository = TempRepository::new();
        repository.git(["config", "gui.autosizefilelists", "false"]);
        let tab = RepoTab::new(Repository::open(&repository.path).unwrap());
        assert!(!tab.autosize_file_lists);
        let outcome = tab
            .operation_receiver
            .expect("a repository refresh should be running")
            .recv_timeout(Duration::from_secs(20))
            .unwrap();
        assert!(matches!(outcome, super::OperationOutcome::Completed { .. }));
    }

    #[test]
    fn saving_textconv_preference_reloads_the_selected_diff() {
        let repository = TempRepository::new();
        repository.git(["config", "user.name", "Rust Git GUI Test"]);
        repository.git(["config", "user.email", "rust-git-gui@example.invalid"]);
        repository.git(["config", "commit.gpgsign", "false"]);
        fs::write(repository.path.join("tracked.txt"), "initial\n").unwrap();
        repository.git(["add", "tracked.txt"]);
        repository.git(["commit", "-qm", "initial"]);
        let mut app = GitGuiApp::new(Repository::open(&repository.path).unwrap());
        finish_operation(&mut app.tabs[0]);
        app.tabs[0].selection = Some(super::Selection::File {
            path: PathBuf::from("tracked.txt"),
            staged: false,
            index_status: ' ',
        });
        app.tabs[0].diff_receiver = None;
        let (sender, receiver) = mpsc::channel();
        sender
            .send(Ok(super::OptionsData {
                global: super::GlobalOptions {
                    textconv_enabled: false,
                    diff_whole_file: true,
                    ..super::GlobalOptions::default()
                },
                repository_options: None,
                repository_spelling_dictionary: Some(String::new()),
                repository_merge_tool: Some(String::new()),
                repository_diff_options: Some(String::new()),
                repository_new_branch_template: Some(String::new()),
                repository_browser_command: Some(String::new()),
                repository_user_name: Some(String::new()),
                repository_user_email: Some(String::new()),
            }))
            .unwrap();
        app.options = Some(super::OptionsDialog {
            max_recent_repositories: Some(10),
            restore_tabs: Some(true),
            show_untracked: Some(true),
            autosize_file_lists: Some(true),
            stage_untracked: Some(super::StageUntrackedPolicy::Ask),
            diff_context_lines: Some(3),
            diff_whole_file: Some(false),
            textconv_enabled: Some(true),
            warn_detached_commit: Some(true),
            prune_during_fetch: Some(false),
            match_tracking_branch: Some(false),
            trust_modification_time: Some(false),
            fast_copy_blame: Some(false),
            copy_blame_threshold: Some(40),
            blame_history_context: Some(7),
            tab_size: Some(8),
            merge_summary: Some(false),
            merge_verbosity: Some(2),
            merge_diffstat: Some(true),
            merge_tool: Some(String::new()),
            diff_options: Some(String::new()),
            commit_message_width: Some(75),
            new_branch_template: Some(String::new()),
            browser_command: Some(String::new()),
            user_name: Some(String::new()),
            user_email: Some(String::new()),
            spelling_dictionary: Some(String::new()),
            ui_font: Some(super::ConfiguredFont::ui_default()),
            diff_font: Some(super::ConfiguredFont::diff_default()),
            repository_root: Some(repository.path.clone()),
            repository_options: None,
            repository_spelling_dictionary: Some(String::new()),
            repository_merge_tool: Some(String::new()),
            repository_diff_options: Some(String::new()),
            repository_new_branch_template: Some(String::new()),
            repository_browser_command: Some(String::new()),
            repository_user_name: Some(String::new()),
            repository_user_email: Some(String::new()),
            receiver: Some(receiver),
            saving: true,
            error: String::new(),
        });
        let context = eframe::egui::Context::default();
        let mut output = context.run_ui(
            eframe::egui::RawInput {
                screen_rect: Some(eframe::egui::Rect::from_min_size(
                    eframe::egui::Pos2::ZERO,
                    eframe::egui::vec2(1440.0, 900.0),
                )),
                ..Default::default()
            },
            |ui| app.show_options(ui.ctx()),
        );
        output.textures_delta.clear();
        assert!(!app.textconv_enabled);
        assert!(app.diff_whole_file);
        assert!(app.tabs[0].diff_whole_file);
        assert!(app.tabs[0].diff_receiver.is_some());
    }

    #[test]
    fn configured_diff_context_is_applied_to_startup_repository() {
        let repository = TempRepository::new();
        let app = GitGuiApp::from_startup_paths(
            Vec::new(),
            repository.path.clone(),
            None,
            Ok(super::GlobalOptions {
                diff_context_lines: 7,
                diff_whole_file: true,
                ..super::GlobalOptions::default()
            }),
        )
        .unwrap();

        assert_eq!(app.diff_context_lines, 7);
        assert_eq!(app.tabs[0].diff_context_lines, 7);
        assert!(app.diff_whole_file);
        assert!(app.tabs[0].diff_whole_file);
    }

    #[test]
    fn window_title_leads_with_active_repository_name() {
        assert_eq!(
            super::repository_window_title(Some(Path::new("C:\\Repos\\git-gui"))),
            "git-gui - Git GUI Rust"
        );
        assert_eq!(super::repository_window_title(None), "Git GUI Rust - egui");
    }

    #[test]
    fn window_title_tracks_active_repository_tab() {
        let first = TempRepository::new();
        let second = TempRepository::new();
        let mut app = GitGuiApp::empty(None);
        app.add_repository(Repository::open(&first.path).unwrap());
        app.add_repository(Repository::open(&second.path).unwrap());
        let context = eframe::egui::Context::default();

        app.update_window_title(&context);
        assert_eq!(
            app.window_title,
            super::repository_window_title(Some(&first.path))
        );
        app.active_tab = 1;
        app.update_window_title(&context);
        assert_eq!(
            app.window_title,
            super::repository_window_title(Some(&second.path))
        );
    }

    #[test]
    fn display_untracked_option_hides_untracked_entries_and_clears_their_selection() {
        let untracked = FileStatus {
            path: PathBuf::from("new.txt"),
            index_status: '?',
            worktree_status: '?',
            is_submodule: false,
        };
        let modified = FileStatus {
            path: PathBuf::from("tracked.txt"),
            index_status: ' ',
            worktree_status: 'M',
            is_submodule: false,
        };
        assert!(super::is_status_visible(&untracked, true));
        assert!(!super::is_status_visible(&untracked, false));
        assert!(super::is_status_visible(&modified, false));

        let repo = TempRepository::new();
        let mut tab = RepoTab::new(Repository::open(&repo.path).unwrap());
        tab.selection = Some(super::Selection::File {
            path: untracked.path,
            staged: false,
            index_status: '?',
        });
        tab.set_show_untracked(false);
        assert!(tab.selection.is_none());
    }

    #[test]
    fn disabling_tab_restore_opens_fallback_and_retains_recent_history() {
        let first = TempRepository::new();
        let second = TempRepository::new();
        let settings = TempRepository::new();
        let session_path = settings.path.join("settings").join("session.json");
        let session = SavedSession {
            version: 3,
            repositories: vec![
                first.path.to_string_lossy().into_owned(),
                second.path.to_string_lossy().into_owned(),
            ],
            active_repository: second.path.to_string_lossy().into_owned(),
            story_overrides: vec![StoryAssignment {
                repository: first.path.to_string_lossy().into_owned(),
                story_id: "191750".to_owned(),
            }],
            group_by_story: true,
            tab_grouping: None,
            expanded_worktrees: vec![first.path.to_string_lossy().into_owned()],
            recent_repositories: vec![second.path.to_string_lossy().into_owned()],
        };
        write_session_file(&session_path, &session).unwrap();

        let app = GitGuiApp::from_startup_paths(
            Vec::new(),
            first.path.clone(),
            Some(session_path),
            Ok(super::GlobalOptions {
                restore_tabs: false,
                ..super::GlobalOptions::default()
            }),
        )
        .unwrap();
        assert_eq!(app.tabs.len(), 1);
        assert_eq!(app.tabs[0].repository.root(), first.path);
        assert!(app.tabs[0].story_override.is_none());
        assert_eq!(app.tab_grouping, super::TabGrouping::Repository);
        assert!(
            app.recent_repositories
                .iter()
                .any(|path| super::same_recent_path(path, &second.path.to_string_lossy()))
        );
    }

    #[test]
    fn chooser_routes_folder_results_and_preserves_input_on_cancel() {
        let mut app = GitGuiApp::empty(None);
        app.open_repository_chooser();
        let context = eframe::egui::Context::default();
        for field in [
            super::ChooserFolder::Open,
            super::ChooserFolder::Create,
            super::ChooserFolder::CloneSource,
            super::ChooserFolder::CloneDestination,
        ] {
            let (sender, receiver) = mpsc::channel();
            app.chooser.as_mut().unwrap().folder_receiver = Some(receiver);
            sender
                .send((field, Some(PathBuf::from("chosen folder"))))
                .unwrap();
            let mut output = context.run_ui(eframe::egui::RawInput::default(), |ui| {
                app.show_repository_chooser(ui.ctx());
            });
            output.textures_delta.clear();
        }
        let chooser = app.chooser.as_ref().unwrap();
        assert_eq!(chooser.path, "chosen folder");
        assert_eq!(chooser.create_path, "chosen folder");
        assert_eq!(chooser.clone_source, "chosen folder");
        assert_eq!(chooser.clone_path, "chosen folder");
        let (sender, receiver) = mpsc::channel();
        app.chooser.as_mut().unwrap().folder_receiver = Some(receiver);
        sender.send((super::ChooserFolder::Open, None)).unwrap();
        let mut output = context.run_ui(eframe::egui::RawInput::default(), |ui| {
            app.show_repository_chooser(ui.ctx());
        });
        output.textures_delta.clear();
        let chooser = app.chooser.as_ref().unwrap();
        assert_eq!(chooser.path, "chosen folder");
        assert!(chooser.error.contains("cancelled or failed"));
        let (sender, receiver) = mpsc::channel();
        app.chooser.as_mut().unwrap().folder_receiver = Some(receiver);
        drop(sender);
        let mut output = context.run_ui(eframe::egui::RawInput::default(), |ui| {
            app.show_repository_chooser(ui.ctx());
        });
        output.textures_delta.clear();
        let chooser = app.chooser.as_ref().unwrap();
        assert!(chooser.folder_receiver.is_none());
        assert!(chooser.error.contains("stopped unexpectedly"));
    }

    #[test]
    fn no_repository_opens_chooser_but_invalid_explicit_path_is_an_error() {
        let settings = TempRepository::new();
        let missing = settings.path.join("missing");
        let session_path = settings.path.join("session.json");
        let app = GitGuiApp::from_startup_paths(
            Vec::new(),
            missing.clone(),
            Some(session_path.clone()),
            Ok(super::GlobalOptions::default()),
        )
        .unwrap();
        assert!(app.tabs.is_empty());
        assert!(app.chooser.is_some());
        assert!(!session_path.exists());
        assert!(
            GitGuiApp::from_startup_paths(
                vec![missing],
                settings.path.clone(),
                None,
                Ok(super::GlobalOptions::default()),
            )
            .is_err()
        );
    }

    #[test]
    fn rescanning_all_tabs_updates_inactive_tabs_and_queues_busy_tabs_once() {
        let first = TempRepository::new();
        let second = TempRepository::new();
        for temp in [&first, &second] {
            temp.git(["config", "user.name", "Rust Git GUI Test"]);
            temp.git(["config", "user.email", "rust-git-gui@example.invalid"]);
            temp.git(["config", "commit.gpgsign", "false"]);
            fs::write(temp.path.join("tracked.txt"), "initial\n").unwrap();
            temp.git(["add", "tracked.txt"]);
            temp.git(["commit", "-qm", "initial"]);
        }
        let mut app = GitGuiApp::new(Repository::open(&first.path).unwrap());
        app.add_repository_path(&second.path).unwrap();
        for tab in &mut app.tabs {
            finish_operation(tab);
        }
        app.active_tab = 0;
        app.tabs[0].commit_message = "first draft".to_owned();
        app.tabs[1].commit_message = "second draft".to_owned();
        fs::write(first.path.join("first.txt"), "new\n").unwrap();
        fs::write(second.path.join("second.txt"), "new\n").unwrap();
        second.git(["branch", "feature/rescan"]);

        let (sender, receiver) = mpsc::channel();
        app.tabs[1].operation_receiver = Some(receiver);
        app.rescan_all_tabs();
        app.rescan_all_tabs();
        assert!(app.tabs[0].operation_running());
        assert!(app.tabs[1].refresh_pending);
        // The existing worker still owns the tab; a rescan must not replace its receiver.
        sender
            .send(super::OperationOutcome::Failed(
                "test operation failed".to_owned(),
            ))
            .unwrap();
        let context = eframe::egui::Context::default();
        let deadline = std::time::Instant::now() + Duration::from_secs(20);
        loop {
            app.poll_tab_workers(&context);
            if app.tabs.iter().all(|tab| {
                !tab.operation_running()
                    && !tab.refresh_pending
                    && tab.branches_receiver.is_none()
                    && tab.commits_receiver.is_none()
            }) {
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "all-tab rescan timed out"
            );
            std::thread::sleep(Duration::from_millis(25));
        }
        assert_eq!(app.active_tab, 0);
        assert_eq!(app.tabs[0].commit_message, "first draft");
        assert_eq!(app.tabs[1].commit_message, "second draft");
        assert_eq!(app.tabs[0].statuses[0].path, PathBuf::from("first.txt"));
        assert_eq!(app.tabs[1].statuses[0].path, PathBuf::from("second.txt"));
        assert!(
            app.tabs[1]
                .branches
                .iter()
                .any(|name| name == "feature/rescan")
        );
        assert_eq!(app.tabs[1].commits[0].subject, "initial");
        assert_eq!(app.tabs[1].status_message, "test operation failed");
        app.poll_tab_workers(&context);
        assert!(app.tabs.iter().all(|tab| !tab.operation_running()));
    }

    #[test]
    fn automation_shortcut_rescans_ignore_native_focus_changes() {
        let temp = TempRepository::new();
        temp.git(["config", "user.name", "Rust Git GUI Test"]);
        temp.git(["config", "user.email", "rust-git-gui@example.invalid"]);
        temp.git(["config", "commit.gpgsign", "false"]);
        fs::write(temp.path.join("tracked.txt"), "initial\n").unwrap();
        temp.git(["add", "tracked.txt"]);
        temp.git(["commit", "-qm", "initial"]);
        let mut app = GitGuiApp::new(Repository::open(&temp.path).unwrap());
        finish_operation(&mut app.tabs[0]);
        let refreshes_before = app.tabs[0].refreshes_started;
        let (sender, receiver) = mpsc::channel();
        sender
            .send(Ok(vec![super::egui_automation::Command::Key {
                key: "F5".to_owned(),
                ctrl: false,
                shift: false,
                alt: false,
            }]))
            .unwrap();
        app.automation = Some(super::egui_automation::Automation::with_receiver(
            None, receiver,
        ));

        let context = eframe::egui::Context::default();
        for native_focus in [false, true, false, true] {
            let mut raw_input = eframe::egui::RawInput {
                focused: native_focus,
                events: vec![eframe::egui::Event::WindowFocused(native_focus)],
                ..Default::default()
            };
            eframe::App::raw_input_hook(&mut app, &context, &mut raw_input);
            let mut output = context.run_ui(raw_input, |ui| app.ui(ui));
            output.textures_delta.clear();
        }

        assert_eq!(
            app.rescan_counts,
            super::RescanCounts {
                shortcut: 1,
                ..Default::default()
            }
        );
        assert_eq!(app.tabs[0].refreshes_started, refreshes_before + 1);
        finish_operation(&mut app.tabs[0]);
    }

    #[test]
    fn regaining_window_focus_rescans_all_tabs_once_without_discarding_drafts() {
        let first = TempRepository::new();
        let second = TempRepository::new();
        for temp in [&first, &second] {
            temp.git(["config", "user.name", "Rust Git GUI Test"]);
            temp.git(["config", "user.email", "rust-git-gui@example.invalid"]);
            temp.git(["config", "commit.gpgsign", "false"]);
            fs::write(temp.path.join("tracked.txt"), "initial\n").unwrap();
            temp.git(["add", "tracked.txt"]);
            temp.git(["commit", "-qm", "initial"]);
        }
        let mut app = GitGuiApp::new(Repository::open(&first.path).unwrap());
        app.add_repository_path(&second.path).unwrap();
        for tab in &mut app.tabs {
            finish_operation(tab);
        }
        app.tabs[0].commit_message = "draft one".to_owned();
        app.tabs[1].commit_message = "draft two".to_owned();
        app.observe_window_focus(false);
        app.observe_window_focus(true);
        assert!(
            app.tabs.iter().all(|tab| !tab.operation_running()),
            "the first focus after starting unfocused must not rescan again"
        );
        app.observe_window_focus(true);
        assert!(app.tabs.iter().all(|tab| !tab.operation_running()));
        app.observe_window_focus(false);
        fs::write(
            first.path.join("outside-change.txt"),
            "changed while unfocused\n",
        )
        .unwrap();
        fs::write(second.path.join("outside-change.txt"), "also changed\n").unwrap();
        app.observe_window_focus(true);
        assert!(app.tabs.iter().all(|tab| tab.operation_running()));
        assert!(app.tabs.iter().all(|tab| !tab.refresh_pending));
        app.observe_window_focus(true);
        assert!(app.tabs.iter().all(|tab| !tab.refresh_pending));

        let context = eframe::egui::Context::default();
        let deadline = std::time::Instant::now() + Duration::from_secs(20);
        loop {
            app.poll_tab_workers(&context);
            if app.tabs.iter().all(|tab| {
                !tab.operation_running()
                    && tab.branches_receiver.is_none()
                    && tab.commits_receiver.is_none()
            }) {
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "focus rescan timed out"
            );
            std::thread::sleep(Duration::from_millis(25));
        }
        assert_eq!(app.tabs[0].commit_message, "draft one");
        assert_eq!(app.tabs[1].commit_message, "draft two");
        assert!(app.tabs.iter().all(|tab| {
            tab.statuses
                .iter()
                .any(|status| status.path == Path::new("outside-change.txt"))
        }));
    }

    #[test]
    fn repository_tabs_keep_state_separate_reuse_roots_and_close_safely() {
        let first = TempRepository::new();
        let second = TempRepository::new();
        let settings = TempRepository::new();
        let session_path = settings.path.join("settings").join("session.json");
        let mut app = GitGuiApp::new(Repository::open(&first.path).unwrap());
        app.session_file = Some(session_path.clone());
        let first_root = app.tabs[0].repository.root().to_string_lossy().into_owned();

        fs::write(first.path.join("first.txt"), "first repository\n").unwrap();
        finish_operation(&mut app.tabs[0]);
        app.tabs[0].execute(Action::Refresh);
        finish_operation(&mut app.tabs[0]);
        assert_eq!(app.tabs[0].statuses.len(), 1);

        app.open_path = second.path.to_string_lossy().into_owned();
        app.open_repository_tab();
        assert_eq!(app.tabs.len(), 2);
        assert_eq!(app.active_tab, 1);
        assert!(app.tabs[1].statuses.is_empty());
        app.tabs[1].worktrees_expanded = true;
        app.tabs[1].set_story_override(Some("654321".to_owned()));
        app.persist_session();
        let second_root = app.tabs[1].repository.root().to_string_lossy().into_owned();
        let saved = read_session_file(&session_path).unwrap().unwrap();
        assert_eq!(saved.repositories.len(), 2);
        assert_eq!(saved.active_repository, second_root);
        assert_eq!(saved.story_overrides.len(), 1);
        assert_eq!(saved.story_overrides[0].story_id, "654321");
        assert_eq!(saved.expanded_worktrees, [second_root.as_str()]);

        app.open_path = first.path.to_string_lossy().into_owned();
        app.open_repository_tab();
        assert_eq!(app.tabs.len(), 2);
        assert_eq!(app.active_tab, 0);
        assert_eq!(app.tabs[0].statuses.len(), 1);
        assert!(app.tabs[1].statuses.is_empty());
        assert_eq!(
            read_session_file(&session_path)
                .unwrap()
                .unwrap()
                .active_repository,
            first_root
        );

        app.close_active_tab();
        assert_eq!(app.tabs.len(), 1);
        assert_eq!(app.tabs[0].repository.root(), second.path);
        let saved = read_session_file(&session_path).unwrap().unwrap();
        assert_eq!(saved.repositories, [second_root.as_str()]);
        assert_eq!(saved.active_repository, second_root);
        assert_eq!(saved.story_overrides.len(), 1);
        app.tabs[0].set_story_override(None);
        app.persist_session();
        assert!(
            read_session_file(&session_path)
                .unwrap()
                .unwrap()
                .story_overrides
                .is_empty()
        );
        app.close_active_tab();
        assert_eq!(app.tabs.len(), 1);
    }

    #[test]
    fn stage_all_asks_before_including_untracked_files() {
        let temp = TempRepository::new();
        temp.git(["config", "user.name", "Rust Git GUI Test"]);
        temp.git(["config", "user.email", "rust-git-gui@example.invalid"]);
        temp.git(["config", "commit.gpgsign", "false"]);
        fs::write(temp.path.join("tracked.txt"), "before\n").unwrap();
        temp.git(["add", "tracked.txt"]);
        temp.git(["commit", "-qm", "initial"]);
        fs::write(temp.path.join("tracked.txt"), "after\n").unwrap();
        fs::write(temp.path.join("untracked.txt"), "new\n").unwrap();

        let mut tab = RepoTab::new(Repository::open(&temp.path).unwrap());
        finish_operation(&mut tab);
        assert_eq!(tab.statuses.len(), 2);

        tab.execute(Action::StageAll);
        assert!(matches!(
            tab.confirmation.take(),
            Some(super::Confirmation::StageUntracked(1))
        ));
        tab.resolve_stage_untracked(false);
        finish_operation(&mut tab);
        assert!(
            tab.statuses
                .iter()
                .find(|status| status.path == PathBuf::from("tracked.txt"))
                .unwrap()
                .is_staged()
        );
        assert_eq!(
            tab.statuses
                .iter()
                .find(|status| status.path == PathBuf::from("untracked.txt"))
                .unwrap()
                .index_status,
            '?'
        );

        tab.execute(Action::StageAll);
        assert!(matches!(
            tab.confirmation.take(),
            Some(super::Confirmation::StageUntracked(1))
        ));
        tab.resolve_stage_untracked(true);
        finish_operation(&mut tab);
        assert!(
            tab.statuses
                .iter()
                .find(|status| status.path == PathBuf::from("untracked.txt"))
                .unwrap()
                .is_staged()
        );
    }

    #[test]
    fn git_operations_run_on_the_worker_one_at_a_time_and_restore_selection() {
        let temp = TempRepository::new();
        temp.git(["config", "user.name", "Rust Git GUI Test"]);
        temp.git(["config", "user.email", "rust-git-gui@example.invalid"]);
        fs::write(temp.path.join("tracked.txt"), "original\n").unwrap();
        temp.git(["add", "tracked.txt"]);
        temp.git(["commit", "-qm", "initial"]);
        fs::write(temp.path.join("tracked.txt"), "changed\n").unwrap();
        let mut tab = RepoTab::new(Repository::open(&temp.path).unwrap());
        assert!(tab.operation_running());
        assert!(tab.statuses.is_empty());
        finish_operation(&mut tab);
        assert_eq!(tab.statuses.len(), 1);

        let path = PathBuf::from("tracked.txt");
        tab.execute(Action::Stage(path.clone()));
        tab.execute(Action::StageAll);
        assert_eq!(
            tab.status_message,
            "Another Git operation is still running."
        );
        finish_operation(&mut tab);
        assert!(tab.statuses[0].is_staged());
        assert!(!tab.statuses[0].is_unstaged());

        tab.execute(Action::ApplyHunk {
            path: path.clone(),
            hunk_index: 0,
            unstage: true,
        });
        finish_operation(&mut tab);
        assert_eq!(tab.status_message, "Hunk unstaged.");
        assert!(matches!(
            &tab.selection,
            Some(super::Selection::File { path: selected, staged: false, .. }) if *selected == path
        ));
    }

    #[test]
    fn commit_worker_clears_message_on_success_and_keeps_it_on_failure() {
        let temp = TempRepository::new();
        temp.git(["config", "user.name", "Rust Git GUI Test"]);
        temp.git(["config", "user.email", "rust-git-gui@example.invalid"]);
        temp.git(["config", "commit.gpgsign", "false"]);
        fs::write(temp.path.join("tracked.txt"), "contents\n").unwrap();
        temp.git(["add", "tracked.txt"]);
        let mut tab = RepoTab::new(Repository::open(&temp.path).unwrap());
        finish_operation(&mut tab);

        tab.commit_message = "first commit\n\nbody".to_owned();
        tab.execute(Action::Commit);
        assert!(finish_operation(&mut tab));
        assert_eq!(tab.status_message, "Committed: first commit");
        assert!(tab.commit_message.is_empty());
        assert!(tab.statuses.is_empty());
        assert!(tab.commits_receiver.is_some());

        tab.commit_message = "nothing staged".to_owned();
        tab.execute(Action::Commit);
        assert!(!finish_operation(&mut tab));
        assert_eq!(tab.commit_message, "nothing staged");
        assert!(!tab.status_message.starts_with("Committed"));

        let (sender, receiver) = mpsc::channel();
        tab.operation_receiver = Some(receiver);
        drop(sender);
        tab.poll_operation(&eframe::egui::Context::default());
        assert!(!tab.operation_running());
        assert_eq!(
            tab.status_message,
            "Git worker stopped before returning a result."
        );
    }

    #[test]
    fn chooser_creates_and_clones_repositories_as_tabs() {
        let settings = TempRepository::new();
        let target = settings.path.join("created");
        let mut app = GitGuiApp::empty(None);
        app.open_repository_chooser();
        let results = super::run_chooser_operation(super::ChooserOperation::Create(target.clone()));
        app.apply_chosen_repositories(results);
        assert!(app.chooser.is_none());
        assert_eq!(app.tabs.len(), 1);
        assert_eq!(app.tabs[0].repository.root(), target);

        app.open_repository_chooser();
        let results = super::run_chooser_operation(super::ChooserOperation::Create(target.clone()));
        app.apply_chosen_repositories(results);
        assert!(
            app.chooser
                .as_ref()
                .unwrap()
                .error
                .contains("already contains")
        );
        assert_eq!(app.tabs.len(), 1);
        let cancelled = super::CancellationToken::default();
        cancelled.cancel();
        let results = super::run_chooser_operation(super::ChooserOperation::Clone {
            source: target.to_string_lossy().into_owned(),
            path: settings.path.join("cancelled"),
            mode: CloneMode::Standard,
            recursive: false,
            cancellation: cancelled,
        });
        app.apply_chosen_repositories(results);
        assert!(
            app.chooser
                .as_ref()
                .unwrap()
                .error
                .contains("Clone cancelled")
        );
        let clone = settings.path.join("clone");
        let results = super::run_chooser_operation(super::ChooserOperation::Clone {
            source: target.to_string_lossy().into_owned(),
            path: clone.clone(),
            mode: CloneMode::FullCopy,
            recursive: false,
            cancellation: super::CancellationToken::default(),
        });
        app.apply_chosen_repositories(results);
        assert!(app.chooser.is_none());
        assert_eq!(app.tabs.len(), 2);
        assert_eq!(app.tabs[1].repository.root(), clone);
    }

    #[test]
    fn refresh_keeps_the_selected_file_and_staging_advances_to_the_next_file() {
        let temp = TempRepository::new();
        temp.git(["config", "user.name", "Rust Git GUI Test"]);
        temp.git(["config", "user.email", "rust-git-gui@example.invalid"]);
        fs::write(temp.path.join("a.txt"), "a\n").unwrap();
        fs::write(temp.path.join("b.txt"), "b\n").unwrap();
        temp.git(["add", "a.txt", "b.txt"]);
        temp.git(["commit", "-qm", "initial"]);
        fs::write(temp.path.join("a.txt"), "a changed\n").unwrap();
        fs::write(temp.path.join("b.txt"), "b changed\n").unwrap();
        let mut tab = RepoTab::new(Repository::open(&temp.path).unwrap());
        finish_operation(&mut tab);
        let selected_path = |tab: &RepoTab| match &tab.selection {
            Some(super::Selection::File { path, staged, .. }) => Some((path.clone(), *staged)),
            _ => None,
        };

        tab.execute(Action::SelectFile {
            path: PathBuf::from("a.txt"),
            index_status: ' ',
            staged: false,
        });
        tab.execute(Action::Refresh);
        finish_operation(&mut tab);
        assert_eq!(selected_path(&tab), Some((PathBuf::from("a.txt"), false)));
        assert!(tab.diff_receiver.is_some());

        tab.execute(Action::Stage(PathBuf::from("a.txt")));
        finish_operation(&mut tab);
        assert_eq!(selected_path(&tab), Some((PathBuf::from("b.txt"), false)));

        tab.execute(Action::Stage(PathBuf::from("b.txt")));
        finish_operation(&mut tab);
        assert_eq!(selected_path(&tab), None);
        assert_eq!(
            tab.diff,
            "Select a staged or unstaged file, or choose a commit."
        );
    }

    #[test]
    fn tracking_branch_names_strip_only_the_remote_name() {
        assert_eq!(
            super::tracking_branch_name("refs/remotes/origin/feature/nested"),
            Some("feature/nested")
        );
        assert_eq!(
            super::tracking_branch_name("refs/remotes/origin/HEAD"),
            Some("HEAD")
        );
        assert_eq!(super::tracking_branch_name("main"), None);
    }

    #[test]
    fn browser_commands_support_quoted_programs_and_arguments() {
        assert_eq!(
            super::parse_browser_command(r#""C:\Program Files\Browser\browser.exe" --new-window"#)
                .unwrap(),
            ["C:\\Program Files\\Browser\\browser.exe", "--new-window"]
        );
        assert_eq!(
            super::parse_browser_command(r#"browser --profile "Work Profile""#).unwrap(),
            ["browser", "--profile", "Work Profile"]
        );
        assert!(super::parse_browser_command(r#""unfinished"#).is_err());
    }

    #[cfg(windows)]
    #[test]
    fn configured_browser_receives_exactly_one_url_argument() {
        let repository = TempRepository::new();
        let recorder = repository.path.join("record-browser.cmd");
        let output = repository.path.join("browser-arguments.txt");
        fs::write(
            &recorder,
            "@echo off\r\n>\"%~dp0browser-arguments.txt\" <nul set /p=\"%*\"\r\n",
        )
        .unwrap();
        repository.git([
            "config",
            "gui.browser",
            &format!("\"{}\"", recorder.display()),
        ]);

        super::open_repository_url(
            &Repository::open(&repository.path).unwrap(),
            "https://example.invalid/story/123?view=full",
        )
        .unwrap();
        for _ in 0..50 {
            if output.exists() {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(
            fs::read_to_string(output).unwrap().trim_matches('"'),
            "https://example.invalid/story/123?view=full"
        );
    }

    #[test]
    fn tab_expansion_respects_column_stops_and_newlines() {
        assert_eq!(super::expand_tabs("a\tb", 4), "a   b");
        assert_eq!(super::expand_tabs("\tab\n\tc", 8), "        ab\n        c");
    }

    #[test]
    fn matching_branch_action_uses_selected_remote_tracking_ref() {
        let temp = TempRepository::new();
        temp.git(["config", "user.name", "Rust Git GUI Test"]);
        temp.git(["config", "user.email", "rust-git-gui@example.invalid"]);
        fs::write(temp.path.join("tracked.txt"), "initial\n").unwrap();
        temp.git(["add", "tracked.txt"]);
        temp.git(["commit", "-qm", "initial"]);
        temp.git(["config", "remote.origin.url", "."]);
        temp.git([
            "config",
            "remote.origin.fetch",
            "+refs/heads/*:refs/remotes/origin/*",
        ]);
        let commit = background_command("git")
            .args(["rev-parse", "HEAD"])
            .current_dir(&temp.path)
            .output()
            .unwrap();
        let commit = String::from_utf8(commit.stdout).unwrap();
        temp.git([
            "update-ref",
            "refs/remotes/origin/feature/nested",
            commit.trim(),
        ]);

        let mut tab = RepoTab::new(Repository::open(&temp.path).unwrap());
        finish_operation(&mut tab);
        tab.remote_branches = vec!["refs/remotes/origin/feature/nested".to_owned()];
        tab.selected_branch = "refs/remotes/origin/feature/nested".to_owned();
        tab.match_tracking_branch = true;
        tab.branch_name = "ignored manual name".to_owned();
        tab.execute(Action::CreateBranch);
        finish_operation(&mut tab);

        assert_eq!(tab.head, "feature/nested");
        assert_eq!(tab.selected_branch, "feature/nested");
        assert!(tab.branch_name.is_empty());
        let upstream = background_command("git")
            .args(["rev-parse", "--abbrev-ref", "@{u}"])
            .current_dir(&temp.path)
            .output()
            .unwrap();
        assert_eq!(
            String::from_utf8(upstream.stdout).unwrap().trim(),
            "origin/feature/nested"
        );
    }

    #[test]
    fn opening_repository_applies_effective_fetch_pruning_setting() {
        let temp = TempRepository::new();
        temp.git(["config", "gui.pruneduringfetch", "true"]);
        temp.git(["config", "gui.matchtrackingbranch", "true"]);
        let mut app = GitGuiApp::empty(None);
        app.add_repository(Repository::open(&temp.path).unwrap());
        assert!(app.tabs[0].prune_on_fetch);
        assert!(app.tabs[0].match_tracking_branch);

        temp.git(["config", "gui.pruneduringfetch", "false"]);
        let second = TempRepository::new();
        second.git(["config", "gui.pruneduringfetch", "false"]);
        app.add_repository(Repository::open(&second.path).unwrap());
        assert!(!app.tabs[1].prune_on_fetch);
        assert!(!app.tabs[1].match_tracking_branch);
    }

    #[test]
    fn remote_actions_confirm_push_set_upstream_and_fetch_on_the_worker() {
        let remote_host = TempRepository::new();
        let remote_path = remote_host
            .path
            .join("remote.git")
            .to_string_lossy()
            .into_owned();
        remote_host.git(["init", "-q", "--bare", remote_path.as_str()]);
        let temp = TempRepository::new();
        temp.git(["config", "user.name", "Rust Git GUI Test"]);
        temp.git(["config", "user.email", "rust-git-gui@example.invalid"]);
        temp.git(["config", "commit.gpgsign", "false"]);
        fs::write(temp.path.join("tracked.txt"), "contents\n").unwrap();
        temp.git(["add", "tracked.txt"]);
        temp.git(["commit", "-qm", "initial"]);
        temp.git(["remote", "add", "mirror", remote_path.as_str()]);
        temp.git(["remote", "add", "origin", remote_path.as_str()]);
        let mut tab = RepoTab::new(Repository::open(&temp.path).unwrap());
        finish_operation(&mut tab);
        assert_eq!(tab.remotes, ["mirror", "origin"]);
        assert_eq!(tab.selected_remote, "origin");
        assert!(tab.upstream.is_none());

        tab.execute(Action::AskPush);
        assert!(!tab.operation_running());
        let confirmation = tab.confirmation.take().unwrap();
        assert!(matches!(
            &confirmation,
            super::Confirmation::Push { remote, set_upstream: true, .. } if remote == "origin"
        ));
        tab.confirm(confirmation);
        finish_operation(&mut tab);
        let head = tab.head.clone();
        assert_eq!(tab.status_message, format!("Pushed '{head}' to origin."));

        assert_eq!(
            tab.upstream.as_ref().map(|upstream| upstream.name.clone()),
            Some(format!("origin/{head}"))
        );

        tab.execute(Action::Fetch);
        finish_operation(&mut tab);
        assert_eq!(tab.status_message, "Fetched origin.");

        let mirror_upstream = super::UpstreamStatus {
            name: "mirror/main".to_owned(),
            ahead: 0,
            behind: 0,
            gone: false,
        };
        assert_eq!(
            super::default_remote(&tab.remotes, Some(&mirror_upstream)),
            "mirror"
        );

        tab.remote_draft = Some(super::RemoteDraft {
            name: "backup".to_owned(),
            url: remote_path.clone(),
        });
        tab.execute(Action::AddRemote {
            name: "backup".to_owned(),
            url: remote_path.clone(),
        });
        finish_operation(&mut tab);
        assert_eq!(tab.status_message, "Added remote 'backup'.");
        assert!(tab.remotes.contains(&"backup".to_owned()));
        assert!(tab.remote_draft.is_none());
        tab.remote_draft = Some(super::RemoteDraft {
            name: "backup".to_owned(),
            url: "keep draft on failure".to_owned(),
        });
        tab.execute(Action::AddRemote {
            name: "backup".to_owned(),
            url: "keep draft on failure".to_owned(),
        });
        finish_operation(&mut tab);
        assert!(tab.status_message.contains("already exists"));
        assert_eq!(
            tab.remote_draft.as_ref().unwrap().url,
            "keep draft on failure"
        );
        tab.commit_message = "keep commit draft".to_owned();
        tab.selected_remote = "origin".to_owned();
        tab.execute(Action::AskRemoveRemote);
        assert!(!tab.operation_running());
        assert!(
            tab.repository
                .remotes()
                .unwrap()
                .contains(&"origin".to_owned())
        );
        let confirmation = tab.confirmation.take().unwrap();
        assert!(
            matches!(&confirmation, super::Confirmation::RemoveRemote(name) if name == "origin")
        );
        tab.confirm(confirmation);
        finish_operation(&mut tab);
        assert_eq!(tab.status_message, "Removed remote 'origin'.");
        assert!(!tab.remotes.contains(&"origin".to_owned()));
        assert!(tab.remotes.contains(&tab.selected_remote));
        assert!(tab.upstream.is_none());
        assert!(
            tab.repository
                .remote_tracking_branches()
                .unwrap()
                .iter()
                .all(|branch| !branch.starts_with("origin/"))
        );
        assert_eq!(tab.head, head);
        assert_eq!(tab.commit_message, "keep commit draft");
        assert!(temp.path.join("tracked.txt").is_file());
    }

    #[test]
    fn push_confirmation_exposes_force_with_lease() {
        let repository = TempRepository::new();
        let mut tab = RepoTab::new(Repository::open(&repository.path).unwrap());
        tab.confirmation = Some(super::Confirmation::Push {
            remote: "origin".to_owned(),
            branch: "main".to_owned(),
            set_upstream: false,
            force_with_lease: true,
        });
        let context = eframe::egui::Context::default();
        let mut shapes = Vec::new();
        for _ in 0..3 {
            let mut output = context.run_ui(
                eframe::egui::RawInput {
                    screen_rect: Some(eframe::egui::Rect::from_min_size(
                        eframe::egui::Pos2::ZERO,
                        eframe::egui::vec2(1000.0, 800.0),
                    )),
                    ..Default::default()
                },
                |ui| tab.show_confirmation(ui.ctx()),
            );
            shapes = output.shapes;
            output.textures_delta.clear();
        }
        assert!(shapes.iter().any(|shape| {
            text_shape_position(
                &shape.shape,
                "Force with lease (replace non-fast-forward remote history)",
            )
            .is_some()
        }));
    }

    #[test]
    fn configured_tools_require_a_file_and_confirm_prompts_before_running() {
        let temp = TempRepository::new();
        temp.git(["config", "user.name", "Rust Git GUI Test"]);
        temp.git(["config", "user.email", "rust-git-gui@example.invalid"]);
        temp.git(["config", "commit.gpgsign", "false"]);
        fs::write(temp.path.join("tracked.txt"), "contents\n").unwrap();
        temp.git(["add", "tracked.txt"]);
        temp.git(["commit", "-qm", "initial"]);
        temp.git(["branch", "production"]);
        temp.git(["config", "gui.basebranches", "production main master"]);
        temp.git([
            "config",
            "guitool.check-@BASE@.cmd",
            "printf '%s|%s|%s|%s|%s|production' \"$GIT_GUITOOL\" \"$FILENAME\" \"$CUR_BRANCH\" \"$ARGS\" \"$REVISION\" > tool-output; printf 'captured output'",
        ]);
        temp.git(["config", "guitool.check-@BASE@.confirm", "true"]);
        temp.git(["config", "guitool.check-@BASE@.needsfile", "true"]);
        temp.git(["config", "guitool.check-@BASE@.argprompt", "Arguments"]);
        temp.git(["config", "guitool.check-@BASE@.revprompt", "Revision"]);
        temp.git(["config", "guitool.check-@BASE@.revunmerged", "true"]);
        temp.git(["config", "guitool.check-@BASE@.norescan", "true"]);

        let mut tab = RepoTab::new(Repository::open(&temp.path).unwrap());
        finish_operation(&mut tab);
        tab.gui_tools =
            super::resolve_gui_tools(&tab.repository, &tab.repository.branches().unwrap())
                .unwrap()
                .0;
        tab.execute(Action::RunTool("check-@BASE@".to_owned()));
        assert_eq!(
            tab.status_message,
            "Running 'check-production' requires a selected file."
        );
        assert!(!tab.operation_running());

        tab.selection = Some(super::Selection::File {
            path: PathBuf::from("tracked.txt"),
            staged: false,
            index_status: ' ',
        });
        tab.execute(Action::RunTool("check-@BASE@".to_owned()));
        let Some(super::Confirmation::RunTool {
            tool,
            filename,
            current_branch,
            args,
            revision,
        }) = tab.confirmation.as_mut()
        else {
            panic!("tool confirmation with argument and revision prompts expected");
        };
        assert_eq!(tool.display_name, "check-production");
        assert_eq!(filename, "tracked.txt");
        assert_eq!(current_branch, &tab.head);
        assert!(args.is_empty() && revision.is_empty());
        *args = "--verbose".to_owned();
        *revision = "HEAD^".to_owned();
        let confirmation = tab.confirmation.take().unwrap();
        tab.confirm(confirmation);
        finish_operation(&mut tab);

        assert_eq!(
            fs::read_to_string(temp.path.join("tool-output")).unwrap(),
            format!(
                "check-@BASE@|tracked.txt|{}|--verbose|HEAD^|production",
                tab.head
            )
        );
        assert_eq!(
            tab.status_message,
            "Tool completed successfully: check-production"
        );
        assert_eq!(
            tab.tool_output.as_ref().map(|(_, output)| output.as_str()),
            Some("captured output")
        );
        assert!(tab.statuses.is_empty());
    }

    #[test]
    fn cancels_a_blocked_fetch_and_refreshes_before_accepting_another_operation() {
        let remote_host = TempRepository::new();
        let remote_path = remote_host.path.join("remote.git");
        remote_host.git(["init", "-q", "--bare", remote_path.to_str().unwrap()]);
        let temp = TempRepository::new();
        temp.git(["config", "user.name", "Rust Git GUI Test"]);
        temp.git(["config", "user.email", "rust-git-gui@example.invalid"]);
        temp.git(["config", "commit.gpgsign", "false"]);
        fs::write(temp.path.join("tracked.txt"), "initial\n").unwrap();
        temp.git(["add", "tracked.txt"]);
        temp.git(["commit", "-qm", "initial"]);
        temp.git(["remote", "add", "origin", remote_path.to_str().unwrap()]);
        let marker = temp.path.join(".git").join("cancel-ready");
        let helper = temp.path.join(".git").join("slow-upload-pack");
        fs::write(
            &helper,
            format!(
                "printf ready > '{}'\nsleep 30\n",
                marker.to_string_lossy().replace('\\', "/")
            ),
        )
        .unwrap();
        let upload_pack = format!("sh '{}'", helper.to_string_lossy().replace('\\', "/"));
        temp.git(["config", "remote.origin.uploadpack", &upload_pack]);
        let mut tab = RepoTab::new(Repository::open(&temp.path).unwrap());
        finish_operation(&mut tab);
        assert!(tab.operation_cancellation.is_none());
        tab.commit_message = "keep my draft".to_owned();
        tab.execute(Action::Fetch);
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while !marker.exists() && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(25));
        }
        let helper_started = marker.exists();
        let cancelled_at = std::time::Instant::now();
        tab.execute(Action::CancelOperation);
        assert!(tab.operation_running());
        assert!(tab.operation_cancellation.as_ref().unwrap().is_cancelled());
        tab.execute(Action::Refresh);
        assert_eq!(
            tab.status_message,
            "Another Git operation is still running."
        );
        finish_operation(&mut tab);
        assert!(helper_started, "the stalled upload-pack did not start");
        assert!(
            cancelled_at.elapsed() < Duration::from_secs(5),
            "cancelling a 30-second helper took {:?}, exceeding 5 seconds",
            cancelled_at.elapsed()
        );
        assert!(!tab.operation_running());
        assert!(tab.operation_cancellation.is_none());
        assert!(tab.status_message.starts_with("Git operation cancelled."));
        assert_eq!(tab.commit_message, "keep my draft");
        assert!(tab.statuses.is_empty());
        temp.git(["config", "--unset", "remote.origin.uploadpack"]);
        tab.execute(Action::Fetch);
        finish_operation(&mut tab);
        assert_eq!(tab.status_message, "Fetched origin.");
        assert!(tab.operation_cancellation.is_none());
    }

    #[test]
    fn merge_conflicts_resolve_with_confirmation_and_commit_the_prefilled_merge_message() {
        let temp = TempRepository::new();
        temp.git(["config", "user.name", "Rust Git GUI Test"]);
        temp.git(["config", "user.email", "rust-git-gui@example.invalid"]);
        temp.git(["config", "commit.gpgsign", "false"]);
        fs::write(temp.path.join("a.txt"), "base\n").unwrap();
        fs::write(temp.path.join("b.txt"), "base\n").unwrap();
        temp.git(["add", "a.txt", "b.txt"]);
        temp.git(["commit", "-qm", "initial"]);
        let main_branch = Repository::open(&temp.path).unwrap().head_label().unwrap();
        temp.git(["switch", "-q", "-c", "feature"]);
        fs::write(temp.path.join("a.txt"), "feature\n").unwrap();
        fs::write(temp.path.join("b.txt"), "feature\n").unwrap();
        temp.git(["commit", "-qam", "feature"]);
        temp.git(["switch", "-q", main_branch.as_str()]);
        fs::write(temp.path.join("a.txt"), "main\n").unwrap();
        fs::write(temp.path.join("b.txt"), "main\n").unwrap();
        temp.git(["commit", "-qam", "main"]);
        let mut tab = RepoTab::new(Repository::open(&temp.path).unwrap());
        finish_operation(&mut tab);

        tab.execute(Action::MergeBranch("feature".to_owned()));
        finish_operation(&mut tab);
        assert!(tab.merge_in_progress);
        assert!(tab.statuses.iter().all(|status| status.is_unmerged()));
        assert!(tab.commit_message.starts_with("Merge branch 'feature'"));

        tab.execute(Action::Stage(PathBuf::from("a.txt")));
        assert!(!tab.operation_running());
        assert!(matches!(
            tab.confirmation.take(),
            Some(super::Confirmation::StageWithMarkers(_))
        ));
        tab.execute(Action::AskResolveConflict {
            path: PathBuf::from("a.txt"),
            side: super::ConflictSide::Theirs,
        });
        let confirmation = tab.confirmation.take().unwrap();
        tab.confirm(confirmation);
        finish_operation(&mut tab);
        assert_eq!(
            tab.status_message,
            "Resolved 'a.txt' using theirs (merged branch)."
        );
        assert_eq!(
            fs::read_to_string(temp.path.join("a.txt"))
                .unwrap()
                .replace("\r\n", "\n"),
            "feature\n"
        );

        tab.execute(Action::StageAll);
        assert!(matches!(
            tab.confirmation.take(),
            Some(super::Confirmation::StageAllWithConflicts(1))
        ));
        fs::write(temp.path.join("b.txt"), "merged by hand\n").unwrap();
        tab.execute(Action::Stage(PathBuf::from("b.txt")));
        assert!(tab.operation_running());
        finish_operation(&mut tab);
        assert!(!tab.statuses.iter().any(|status| status.is_unmerged()));

        tab.execute(Action::Commit);
        finish_operation(&mut tab);
        assert!(!tab.merge_in_progress);
        assert!(tab.commit_message.is_empty());
        assert!(
            tab.status_message
                .starts_with("Committed: Merge branch 'feature'")
        );
    }

    #[test]
    fn local_tag_actions_refresh_list_preserve_drafts_and_confirm_deletion() {
        let temp = TempRepository::new();
        temp.git(["config", "user.name", "Rust Git GUI Test"]);
        temp.git(["config", "user.email", "rust-git-gui@example.invalid"]);
        temp.git([
            "-c",
            "commit.gpgsign=false",
            "commit",
            "--allow-empty",
            "-qm",
            "initial",
        ]);
        let mut tab = RepoTab::new(Repository::open(&temp.path).unwrap());
        finish_operation(&mut tab);
        tab.commit_message = "keep commit draft".to_owned();
        tab.tag_draft = Some(super::TagDraft {
            name: "v1".to_owned(),
            message: "notes".to_owned(),
            ..super::TagDraft::default()
        });
        tab.execute(Action::CreateTag {
            name: "v1".to_owned(),
            target: "HEAD".to_owned(),
            message: Some("notes".to_owned()),
            signed: false,
        });
        finish_operation(&mut tab);
        let data = tab
            .branches_receiver
            .take()
            .unwrap()
            .recv_timeout(Duration::from_secs(20))
            .unwrap()
            .unwrap();
        assert_eq!(data.tags, ["v1"]);
        tab.tags = data.tags;
        assert_eq!(tab.status_message, "Created local tag 'v1'.");
        assert!(tab.tag_draft.as_ref().unwrap().name.is_empty());
        tab.tag_draft.as_mut().unwrap().name = "v1".to_owned();
        tab.execute(Action::CreateTag {
            name: "v1".to_owned(),
            target: "HEAD".to_owned(),
            message: None,
            signed: false,
        });
        finish_operation(&mut tab);
        assert!(tab.status_message.contains("already exists"));
        assert_eq!(tab.tag_draft.as_ref().unwrap().name, "v1");
        let missing_signer = temp.path.join("missing-gpg-program");
        temp.git(["config", "gpg.format", "openpgp"]);
        temp.git(["config", "gpg.program", missing_signer.to_str().unwrap()]);
        temp.git(["config", "user.signingkey", "test-signing-key"]);
        tab.execute(Action::CreateTag {
            name: "v2".to_owned(),
            target: "HEAD".to_owned(),
            message: Some("signed notes".to_owned()),
            signed: true,
        });
        finish_operation(&mut tab);
        assert!(tab.status_message.contains("create signed tag"));
        assert_eq!(tab.repository.tags().unwrap(), ["v1"]);
        assert_eq!(tab.tag_draft.as_ref().unwrap().name, "v1");
        tab.execute(Action::AskDeleteTag("v1".to_owned()));
        assert!(!tab.operation_running());
        assert_eq!(tab.repository.tags().unwrap(), ["v1"]);
        let confirmation = tab.confirmation.take().unwrap();
        assert!(matches!(&confirmation, super::Confirmation::DeleteTag(name) if name == "v1"));
        tab.confirm(confirmation);
        finish_operation(&mut tab);
        let data = tab
            .branches_receiver
            .take()
            .unwrap()
            .recv_timeout(Duration::from_secs(20))
            .unwrap()
            .unwrap();
        assert!(data.tags.is_empty());
        assert_eq!(tab.status_message, "Deleted local tag 'v1'.");
        assert_eq!(tab.commit_message, "keep commit draft");
    }

    #[test]
    fn remote_tag_actions_confirm_mutations_and_invalidate_remote_lists() {
        let temp = TempRepository::new();
        temp.git(["config", "user.name", "Rust Git GUI Test"]);
        temp.git(["config", "user.email", "rust-git-gui@example.invalid"]);
        temp.git([
            "-c",
            "commit.gpgsign=false",
            "commit",
            "--allow-empty",
            "-qm",
            "initial",
        ]);
        let remote_path = temp.path.join("remote.git");
        temp.git(["init", "--bare", "-q", remote_path.to_str().unwrap()]);
        let repository = Repository::open(&temp.path).unwrap();
        repository.create_tag("v1", "HEAD", None).unwrap();
        repository
            .add_remote("origin", remote_path.to_str().unwrap())
            .unwrap();
        let mut tab = RepoTab::new(repository);
        finish_operation(&mut tab);
        tab.commit_message = "keep draft".to_owned();
        tab.tag_draft = Some(super::TagDraft {
            remote: "origin".to_owned(),
            ..super::TagDraft::default()
        });
        tab.execute(Action::AskPushTag {
            remote: "origin".to_owned(),
            name: "v1".to_owned(),
        });
        assert!(!tab.operation_running());
        assert!(
            tab.repository
                .remote_tags("origin", &super::CancellationToken::default())
                .unwrap()
                .is_empty()
        );
        let confirmation = tab.confirmation.take().unwrap();
        assert!(
            matches!(&confirmation, super::Confirmation::PushTag { remote, name } if remote == "origin" && name == "v1")
        );
        tab.confirm(confirmation);
        assert!(tab.operation_cancellation.is_some());
        finish_operation(&mut tab);
        assert_eq!(tab.status_message, "Pushed tag 'v1' to 'origin'.");
        assert!(tab.tag_draft.as_ref().unwrap().remote_tags.is_none());
        tab.execute(Action::LoadRemoteTags("origin".to_owned()));
        assert!(tab.operation_cancellation.is_some());
        finish_operation(&mut tab);
        assert_eq!(
            tab.tag_draft.as_ref().unwrap().remote_tags.as_deref(),
            Some(["v1".to_owned()].as_slice())
        );
        tab.execute(Action::AskDeleteRemoteTag {
            remote: "origin".to_owned(),
            name: "v1".to_owned(),
        });
        assert!(!tab.operation_running());
        let confirmation = tab.confirmation.take().unwrap();
        assert!(
            matches!(&confirmation, super::Confirmation::DeleteRemoteTag { remote, name } if remote == "origin" && name == "v1")
        );
        tab.confirm(confirmation);
        assert!(tab.tag_draft.as_ref().unwrap().remote_tags.is_none());
        finish_operation(&mut tab);
        assert_eq!(tab.status_message, "Deleted tag 'v1' from 'origin'.");
        assert_eq!(tab.repository.tags().unwrap(), ["v1"]);
        tab.execute(Action::LoadRemoteTags("origin".to_owned()));
        finish_operation(&mut tab);
        assert!(
            tab.tag_draft
                .as_ref()
                .unwrap()
                .remote_tags
                .as_ref()
                .unwrap()
                .is_empty()
        );
        tab.execute(Action::LoadRemoteTags("origin".to_owned()));
        tab.tag_draft.as_mut().unwrap().remote = "other".to_owned();
        finish_operation(&mut tab);
        assert!(tab.tag_draft.as_ref().unwrap().remote_tags.is_none());
        assert_eq!(tab.commit_message, "keep draft");
    }

    #[test]
    fn parent_blame_navigation_preserves_history_and_rejects_stale_results() {
        use eframe::egui;

        fn frame(
            context: &egui::Context,
            tab: &mut RepoTab,
            events: Vec<egui::Event>,
        ) -> Vec<egui::epaint::ClippedShape> {
            let mut output = context.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1440.0, 1100.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| tab.show_file_browser(ui.ctx()),
            );
            output.textures_delta.clear();
            output.shapes
        }
        fn click(position: egui::Pos2, button: egui::PointerButton) -> Vec<egui::Event> {
            vec![
                egui::Event::PointerMoved(position),
                egui::Event::PointerButton {
                    pos: position,
                    button,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
                egui::Event::PointerButton {
                    pos: position,
                    button,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                },
            ]
        }
        fn position(shapes: &[egui::epaint::ClippedShape], label: &str) -> egui::Pos2 {
            shapes
                .iter()
                .find_map(|shape| text_shape_position(&shape.shape, label))
                .unwrap_or_else(|| panic!("missing {label}"))
        }

        let temp = TempRepository::new();
        temp.git(["config", "user.name", "Rust Git GUI Test"]);
        temp.git(["config", "user.email", "rust-git-gui@example.invalid"]);
        temp.git(["config", "commit.gpgsign", "false"]);
        fs::write(temp.path.join("text.txt"), "first\nold\nlast\n").unwrap();
        fs::write(temp.path.join("other.txt"), "other\n").unwrap();
        temp.git(["add", "--all"]);
        temp.git(["commit", "-qm", "initial"]);
        let repository = Repository::open(&temp.path).unwrap();
        let root_commit = repository.tree_files("HEAD").unwrap()[0].commit_id.clone();
        fs::write(temp.path.join("text.txt"), "first\nmiddle\nlast\n").unwrap();
        temp.git(["add", "--all"]);
        temp.git(["commit", "-qm", "middle change"]);
        let parent_commit = repository.tree_files("HEAD").unwrap()[0].commit_id.clone();
        fs::write(temp.path.join("text.txt"), "first\nchanged\nlast\n").unwrap();
        temp.git(["add", "--all"]);
        temp.git(["commit", "-qm", "change line"]);
        fs::write(temp.path.join("text.txt"), "keep local edit\n").unwrap();
        let mut tab = RepoTab::new(repository);
        finish_operation(&mut tab);
        tab.commit_message = "keep message".to_owned();
        let before = tab.repository.status().unwrap();
        let refreshes_before = tab.refreshes_started;
        tab.file_browser = Some(super::FileBrowser {
            source: super::FileBrowserSource::Committed,
            revision: "HEAD".to_owned(),
            filter: String::new(),
            files: None,
            working_files: None,
            preview: None,
            blame_history: Vec::new(),
            blame_scroll_to: None,
        });
        tab.execute(Action::LoadTree("HEAD".to_owned()));
        finish_operation(&mut tab);
        let file = tab
            .file_browser
            .as_ref()
            .unwrap()
            .files
            .as_ref()
            .unwrap()
            .iter()
            .find(|file| file.path == Path::new("text.txt"))
            .unwrap()
            .clone();
        tab.execute(Action::BlameFile {
            revision: "HEAD".to_owned(),
            file: file.clone(),
        });
        finish_operation(&mut tab);
        let original_preview = tab.file_browser.as_ref().unwrap().preview.clone();
        let Some((_, super::FilePreview::Blame(lines))) = &original_preview else {
            panic!("expected blame");
        };
        let changed_line = lines[1].clone();
        let context = egui::Context::default();
        for _ in 0..2 {
            frame(&context, &mut tab, Vec::new());
        }
        let shapes = frame(&context, &mut tab, Vec::new());
        let commit = position(&shapes, &file.commit_id[..12]);
        frame(
            &context,
            &mut tab,
            click(commit, egui::PointerButton::Secondary),
        );
        frame(&context, &mut tab, Vec::new());
        let shapes = frame(&context, &mut tab, Vec::new());
        let menu = position(&shapes, "Blame Parent Commit");
        frame(
            &context,
            &mut tab,
            click(menu, egui::PointerButton::Primary),
        );
        assert!(tab.operation_running());
        finish_operation(&mut tab);
        let browser = tab.file_browser.as_ref().unwrap();
        assert_eq!(browser.revision, parent_commit);
        assert_eq!(browser.files.as_ref().unwrap().len(), 2);
        assert_eq!(browser.blame_history.len(), 1);
        assert_eq!(browser.blame_scroll_to, Some(2));
        let Some((_, super::FilePreview::Blame(lines))) = &browser.preview else {
            panic!("expected parent blame");
        };
        assert_eq!(lines[1].text, "middle");
        let middle_line = lines[1].clone();
        let parent_preview = browser.preview.clone();
        tab.execute(Action::BlameParent {
            revision: parent_commit.clone(),
            path: PathBuf::from("text.txt"),
            line: middle_line,
        });
        finish_operation(&mut tab);
        let browser = tab.file_browser.as_ref().unwrap();
        assert_eq!(browser.revision, root_commit);
        assert_eq!(browser.blame_history.len(), 2);
        let Some((_, super::FilePreview::Blame(lines))) = &browser.preview else {
            panic!("expected root blame");
        };
        assert_eq!(lines[1].text, "old");
        let root_line = lines[1].clone();
        let root_preview = browser.preview.clone();
        tab.execute(Action::BlameParent {
            revision: root_commit,
            path: PathBuf::from("text.txt"),
            line: root_line,
        });
        finish_operation(&mut tab);
        assert!(tab.status_message.contains("no earlier file version"));
        assert_eq!(tab.file_browser.as_ref().unwrap().preview, root_preview);
        assert_eq!(tab.file_browser.as_ref().unwrap().blame_history.len(), 2);
        tab.execute(Action::BlameBack);
        assert_eq!(tab.file_browser.as_ref().unwrap().revision, parent_commit);
        assert_eq!(tab.file_browser.as_ref().unwrap().preview, parent_preview);
        assert_eq!(tab.file_browser.as_ref().unwrap().blame_history.len(), 1);
        let shapes = frame(&context, &mut tab, Vec::new());
        let back = position(&shapes, "Back to Previous Blame");
        frame(
            &context,
            &mut tab,
            click(back, egui::PointerButton::Primary),
        );
        let browser = tab.file_browser.as_ref().unwrap();
        assert_eq!(browser.revision, "HEAD");
        assert_eq!(browser.preview, original_preview);
        assert!(browser.blame_history.is_empty());
        assert_eq!(browser.blame_scroll_to, Some(2));
        tab.execute(Action::BlameParent {
            revision: "HEAD".to_owned(),
            path: PathBuf::from("text.txt"),
            line: changed_line,
        });
        tab.file_browser.as_mut().unwrap().revision = "different snapshot".to_owned();
        finish_operation(&mut tab);
        let browser = tab.file_browser.as_ref().unwrap();
        assert_eq!(browser.revision, "different snapshot");
        assert_eq!(browser.preview, original_preview);
        assert!(browser.blame_history.is_empty());
        assert_eq!(tab.repository.status().unwrap(), before);
        assert_eq!(tab.commit_message, "keep message");
        assert_eq!(tab.refreshes_started, refreshes_before);
    }

    #[test]
    fn committed_file_browser_workers_preview_and_reject_stale_results() {
        use eframe::egui;

        let temp = TempRepository::new();
        temp.git(["config", "user.name", "Rust Git GUI Test"]);
        temp.git(["config", "user.email", "rust-git-gui@example.invalid"]);
        fs::write(temp.path.join("text.txt"), "committed\n").unwrap();
        temp.git(["add", "text.txt"]);
        temp.git(["-c", "commit.gpgsign=false", "commit", "-qm", "initial"]);
        fs::write(temp.path.join("binary.dat"), [0, 255]).unwrap();
        fs::write(temp.path.join("legacy.txt"), [255, 254, 1]).unwrap();
        temp.git(["add", "binary.dat", "legacy.txt"]);
        temp.git([
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-qm",
            "binary previews",
        ]);
        fs::write(temp.path.join("text.txt"), "working draft\n").unwrap();
        let mut tab = RepoTab::new(Repository::open(&temp.path).unwrap());
        finish_operation(&mut tab);
        tab.commit_message = "keep message".to_owned();
        tab.file_browser = Some(super::FileBrowser {
            source: super::FileBrowserSource::Committed,
            revision: "HEAD".to_owned(),
            filter: String::new(),
            files: None,
            working_files: None,
            preview: None,
            blame_history: Vec::new(),
            blame_scroll_to: None,
        });
        tab.execute(Action::LoadTree("HEAD".to_owned()));
        finish_operation(&mut tab);
        let files = tab.file_browser.as_ref().unwrap().files.clone().unwrap();
        assert_eq!(files.len(), 3);
        for (name, expected) in [
            ("text.txt", "committed\n"),
            (
                "binary.dat",
                "Binary file (2 bytes); text preview is unavailable.",
            ),
            (
                "legacy.txt",
                "Non-UTF-8 file (3 bytes); text preview is unavailable.",
            ),
        ] {
            let file = files
                .iter()
                .find(|file| file.path == Path::new(name))
                .unwrap()
                .clone();
            tab.execute(Action::PreviewBlob {
                revision: "HEAD".to_owned(),
                file,
            });
            finish_operation(&mut tab);
            assert_eq!(
                tab.file_browser.as_ref().unwrap().preview.as_ref().unwrap(),
                &(
                    PathBuf::from(name),
                    super::FilePreview::Contents(expected.to_owned())
                )
            );
        }
        let file = files
            .iter()
            .find(|file| file.path == Path::new("text.txt"))
            .unwrap()
            .clone();
        tab.execute(Action::BlameFile {
            revision: "HEAD".to_owned(),
            file: file.clone(),
        });
        finish_operation(&mut tab);
        let preview = &tab
            .file_browser
            .as_ref()
            .unwrap()
            .preview
            .as_ref()
            .unwrap()
            .1;
        let super::FilePreview::Blame(lines) = preview else {
            panic!("blame action should populate structured blame rows");
        };
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].author, "Rust Git GUI Test");
        assert_eq!(lines[0].summary, "initial");
        assert_eq!(lines[0].text, "committed");
        let blamed_commit = lines[0].commit_id.clone();
        let previous_preview = tab.file_browser.as_ref().unwrap().preview.clone();
        temp.git([
            "-c",
            "commit.gpgsign=false",
            "commit",
            "--allow-empty",
            "-qm",
            "later commit",
        ]);
        let before_inspection = tab.repository.status().unwrap();
        let refreshes_before = tab.refreshes_started;
        let context = egui::Context::default();
        let mut position = None;
        for _ in 0..2 {
            let mut output = context.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1440.0, 1100.0),
                    )),
                    ..Default::default()
                },
                |ui| tab.show_file_browser(ui.ctx()),
            );
            output.textures_delta.clear();
            position = output
                .shapes
                .iter()
                .find_map(|shape| text_shape_position(&shape.shape, &blamed_commit[..12]));
        }
        let position = position.expect("blame commit button should be visible");
        let mut output = context.run_ui(
            egui::RawInput {
                events: vec![
                    egui::Event::PointerMoved(position),
                    egui::Event::PointerButton {
                        pos: position,
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        modifiers: egui::Modifiers::NONE,
                    },
                    egui::Event::PointerButton {
                        pos: position,
                        button: egui::PointerButton::Primary,
                        pressed: false,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
                ..Default::default()
            },
            |ui| tab.show_file_browser(ui.ctx()),
        );
        output.textures_delta.clear();
        assert!(tab.operation_running());
        finish_operation(&mut tab);
        let (shown_commit, patch) = tab.blame_commit_preview.as_ref().unwrap();
        assert_eq!(shown_commit, &blamed_commit);
        assert!(patch.contains(&format!("commit {blamed_commit}")));
        assert!(patch.contains("initial"));
        assert!(patch.contains("+committed"));
        assert!(!patch.contains("later commit"));
        assert!(!patch.contains("working draft"));
        assert_eq!(tab.file_browser.as_ref().unwrap().preview, previous_preview);
        assert_eq!(tab.commit_message, "keep message");
        assert_eq!(tab.repository.status().unwrap(), before_inspection);
        assert_eq!(tab.refreshes_started, refreshes_before);
        tab.execute(Action::ShowBlameHistory(blamed_commit.clone()));
        finish_operation(&mut tab);
        let history = tab.blame_history_preview.as_ref().unwrap();
        assert_eq!(history.commit_id, blamed_commit);
        assert_eq!(history.radius, 7);
        assert!(
            history
                .commits
                .iter()
                .any(|commit| commit.subject == "initial")
        );
        assert!(
            history
                .commits
                .iter()
                .any(|commit| commit.subject == "later commit")
        );
        let mut history_shapes = Vec::new();
        for _ in 0..2 {
            let mut history_output = context.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1440.0, 1100.0),
                    )),
                    ..Default::default()
                },
                |ui| tab.show_blame_history_preview(ui.ctx()),
            );
            history_shapes = history_output.shapes;
            history_output.textures_delta.clear();
        }
        assert!(
            ["Blame History", "initial", "later commit"]
                .iter()
                .all(|text| {
                    history_shapes
                        .iter()
                        .any(|shape| text_shape_position(&shape.shape, text).is_some())
                })
        );
        let previous_commit_preview = tab.blame_commit_preview.clone();
        tab.execute(Action::ShowBlameCommit("--invalid-revision".to_owned()));
        finish_operation(&mut tab);
        assert!(tab.status_message.contains("full Git object hash"));
        assert_eq!(tab.blame_commit_preview, previous_commit_preview);
        let context = eframe::egui::Context::default();
        let mut output = context.run_ui(eframe::egui::RawInput::default(), |ui| {
            tab.show_blame_commit_preview(ui.ctx());
        });
        output.textures_delta.clear();
        for name in ["binary.dat", "legacy.txt"] {
            let file = files
                .iter()
                .find(|file| file.path == Path::new(name))
                .unwrap()
                .clone();
            tab.execute(Action::BlameFile {
                revision: "HEAD".to_owned(),
                file,
            });
            finish_operation(&mut tab);
            assert!(tab.status_message.contains("UTF-8 text files"));
            assert_eq!(tab.file_browser.as_ref().unwrap().preview, previous_preview);
        }
        tab.execute(Action::BlameFile {
            revision: "HEAD".to_owned(),
            file,
        });
        tab.file_browser.as_mut().unwrap().revision = "different revision".to_owned();
        tab.file_browser.as_mut().unwrap().preview = None;
        finish_operation(&mut tab);
        assert!(tab.file_browser.as_ref().unwrap().preview.is_none());
        tab.file_browser.as_mut().unwrap().revision = "HEAD".to_owned();
        let context = eframe::egui::Context::default();
        let mut output = context.run_ui(eframe::egui::RawInput::default(), |ui| {
            tab.show_file_browser(ui.ctx());
        });
        output.textures_delta.clear();
        tab.execute(Action::LoadTree("HEAD".to_owned()));
        tab.file_browser.as_mut().unwrap().revision = "missing".to_owned();
        finish_operation(&mut tab);
        assert!(tab.file_browser.as_ref().unwrap().files.is_none());
        tab.execute(Action::LoadTree("missing".to_owned()));
        finish_operation(&mut tab);
        assert!(tab.status_message.contains("could not"));
        assert!(tab.file_browser.as_ref().unwrap().files.is_none());

        fs::write(temp.path.join("untracked.txt"), "new file\n").unwrap();
        let before = tab.repository.status().unwrap();
        tab.execute(Action::LoadWorkingTree);
        finish_operation(&mut tab);
        let working_files = tab
            .file_browser
            .as_ref()
            .unwrap()
            .working_files
            .as_ref()
            .unwrap();
        assert!(
            working_files
                .iter()
                .any(|path| path == Path::new("text.txt"))
        );
        assert!(
            working_files
                .iter()
                .any(|path| path == Path::new("untracked.txt"))
        );
        tab.execute(Action::PreviewWorkingFile(PathBuf::from("text.txt")));
        finish_operation(&mut tab);
        assert_eq!(
            tab.file_browser.as_ref().unwrap().preview.as_ref().unwrap(),
            &(
                PathBuf::from("text.txt"),
                super::FilePreview::Contents("working draft\n".to_owned())
            )
        );
        tab.execute(Action::PreviewWorkingFile(PathBuf::from("untracked.txt")));
        finish_operation(&mut tab);
        assert_eq!(
            tab.file_browser.as_ref().unwrap().preview.as_ref().unwrap(),
            &(
                PathBuf::from("untracked.txt"),
                super::FilePreview::Contents("new file\n".to_owned())
            )
        );
        assert_eq!(tab.repository.status().unwrap(), before);
        assert_eq!(tab.commit_message, "keep message");
        assert_eq!(
            fs::read_to_string(temp.path.join("text.txt")).unwrap(),
            "working draft\n"
        );
    }

    #[test]
    fn submodule_conflict_controls_explain_index_only_resolution_and_disable_file_tools() {
        use eframe::egui;

        let temp = TempRepository::new();
        let mut tab = RepoTab::new(Repository::open(&temp.path).unwrap());
        finish_operation(&mut tab);
        tab.statuses = vec![FileStatus {
            path: PathBuf::from("module"),
            index_status: 'U',
            worktree_status: 'U',
            is_submodule: true,
        }];
        tab.selection = Some(super::Selection::File {
            path: PathBuf::from("module"),
            staged: false,
            index_status: 'U',
        });
        tab.commit_message = "keep draft".to_owned();
        tab.set_diff("Submodule module has conflicting commits.".to_owned());
        fn frame(
            context: &egui::Context,
            tab: &mut RepoTab,
            click: Option<egui::Pos2>,
        ) -> Vec<egui::epaint::ClippedShape> {
            let events = click.map_or_else(Vec::new, |pos| {
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        modifiers: egui::Modifiers::NONE,
                    },
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed: false,
                        modifiers: egui::Modifiers::NONE,
                    },
                ]
            });
            let mut output = context.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1440.0, 900.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| {
                    tab.ui(ui);
                },
            );
            output.textures_delta.clear();
            output.shapes
        }
        fn contains(shape: &egui::Shape, text: &str) -> bool {
            match shape {
                egui::Shape::Vec(shapes) => shapes.iter().any(|shape| contains(shape, text)),
                egui::Shape::Text(shape) => shape.galley.text().contains(text),
                _ => false,
            }
        }
        let context = egui::Context::default();
        for _ in 0..3 {
            frame(&context, &mut tab, None);
        }
        for label in ["Open Merge Tool...", "Show Base Version"] {
            let shapes = frame(&context, &mut tab, None);
            let position = shapes
                .iter()
                .find_map(|shape| text_shape_position(&shape.shape, label))
                .unwrap();
            frame(&context, &mut tab, Some(position));
            assert!(!tab.operation_running());
            assert!(tab.confirmation.is_none());
        }
        let shapes = frame(&context, &mut tab, None);
        let ours = shapes
            .iter()
            .find_map(|shape| text_shape_position(&shape.shape, "Use Ours (current branch)"))
            .unwrap();
        frame(&context, &mut tab, Some(ours));
        assert!(matches!(
            tab.confirmation,
            Some(super::Confirmation::ResolveConflict {
                index_only: true,
                ..
            })
        ));
        assert!(!tab.operation_running());
        tab.statuses[0].is_submodule = false;
        let mut shapes = Vec::new();
        for _ in 0..3 {
            shapes = frame(&context, &mut tab, None);
        }
        assert!(
            shapes
                .iter()
                .any(|shape| contains(&shape.shape, "local edits stay unchanged"))
        );
        assert!(
            shapes
                .iter()
                .any(|shape| contains(&shape.shape, "may differ from the selected commit"))
        );
        let cancel = shapes
            .iter()
            .find_map(|shape| text_shape_position(&shape.shape, "Cancel"))
            .unwrap();
        frame(&context, &mut tab, Some(cancel));
        assert!(tab.confirmation.is_none());
        assert!(!tab.operation_running());
        assert_eq!(tab.commit_message, "keep draft");
        assert!(tab.statuses[0].is_unmerged());
    }

    #[test]
    fn merge_tool_requires_confirmation_and_runs_on_the_worker() {
        let temp = TempRepository::new();
        temp.git(["config", "user.name", "Rust Git GUI Test"]);
        temp.git(["config", "user.email", "rust-git-gui@example.invalid"]);
        fs::write(temp.path.join("conflict.txt"), "base\n").unwrap();
        temp.git(["add", "conflict.txt"]);
        temp.git(["commit", "-qm", "base"]);
        let main = Repository::open(&temp.path).unwrap().head_label().unwrap();
        temp.git(["switch", "-q", "-c", "theirs"]);
        fs::write(temp.path.join("conflict.txt"), "theirs\n").unwrap();
        temp.git(["commit", "-qam", "theirs"]);
        temp.git(["switch", "-q", main.as_str()]);
        fs::write(temp.path.join("conflict.txt"), "ours\n").unwrap();
        temp.git(["commit", "-qam", "ours"]);
        let output = background_command("git")
            .args(["merge", "theirs"])
            .current_dir(&temp.path)
            .output()
            .unwrap();
        assert!(!output.status.success());
        temp.git(["config", "merge.guitool", "fixture"]);
        temp.git([
            "config",
            "mergetool.fixture.cmd",
            "echo invoked > \"$MERGED.marker\"",
        ]);
        temp.git(["config", "mergetool.fixture.trustExitCode", "true"]);
        let mut tab = RepoTab::new(Repository::open(&temp.path).unwrap());
        finish_operation(&mut tab);
        tab.execute(Action::ShowConflictBase(PathBuf::from("conflict.txt")));
        finish_operation(&mut tab);
        assert_eq!(
            tab.conflict_base_preview,
            Some((PathBuf::from("conflict.txt"), "base\n".to_owned()))
        );
        assert!(tab.merge_in_progress);
        assert!(
            tab.statuses
                .iter()
                .any(|status| { status.path == Path::new("conflict.txt") && status.is_unmerged() })
        );
        tab.execute(Action::AskRunMergeTool(PathBuf::from("conflict.txt")));
        assert!(!tab.operation_running());
        let confirmation = tab.confirmation.take().unwrap();
        assert!(matches!(confirmation, super::Confirmation::RunMergeTool(_)));
        assert!(!temp.path.join("conflict.txt.marker").exists());
        tab.confirm(confirmation);
        assert!(tab.operation_running());
        finish_operation(&mut tab);
        assert!(temp.path.join("conflict.txt.marker").is_file());
        assert!(
            tab.status_message
                .contains("Review the result before committing")
        );
        assert!(tab.statuses.iter().any(|status| {
            status.path == Path::new("conflict.txt") && status.is_staged() && !status.is_unmerged()
        }));
        assert!(fs::read_to_string(temp.path.join("conflict.txt")).is_ok());
    }

    #[test]
    fn diff_gutter_stays_fixed_and_wheel_scrolls_over_line_numbers() {
        use eframe::egui;

        fn frame(
            context: &egui::Context,
            tab: &mut RepoTab,
            size: egui::Vec2,
            events: Vec<egui::Event>,
        ) -> Vec<egui::epaint::ClippedShape> {
            let mut output = context.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                    events,
                    ..Default::default()
                },
                |ui| {
                    tab.ui(ui);
                },
            );
            output.textures_delta.clear();
            output.shapes
        }
        fn text_shape<'a>(
            shapes: &'a [egui::epaint::ClippedShape],
            value: &str,
        ) -> &'a egui::epaint::TextShape {
            shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.text() == value => Some(text),
                    _ => None,
                })
                .unwrap_or_else(|| panic!("missing text {value:?}"))
        }
        fn wheel(position: egui::Pos2, delta: egui::Vec2) -> Vec<egui::Event> {
            vec![
                egui::Event::PointerMoved(position),
                egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta,
                    phase: egui::TouchPhase::Move,
                    source: egui::MouseWheelSource::Wheel,
                    modifiers: egui::Modifiers::NONE,
                },
            ]
        }

        let temp = TempRepository::new();
        let mut tab = RepoTab::new(Repository::open(&temp.path).unwrap());
        finish_operation(&mut tab);
        let long_line = format!(" scroll-row-01 {}", "long text ".repeat(80));
        let lines = (2..=100)
            .map(|line| format!(" scroll-row-{line:02}\n"))
            .collect::<String>();
        tab.set_diff(format!("@@ -1,100 +1,100 @@\n{long_line}\n{lines}"));
        for size in [egui::vec2(1440.0, 900.0), egui::vec2(800.0, 600.0)] {
            let context = egui::Context::default();
            for _ in 0..3 {
                frame(&context, &mut tab, size, Vec::new());
            }
            let shapes = frame(&context, &mut tab, size, Vec::new());
            let number = text_shape(&shapes, "    1").pos;
            let text = text_shape(&shapes, &long_line).pos;
            let gutter = shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Rect(rect)
                        if rect.fill == egui::Color32::from_rgb(240, 240, 240)
                            && (rect.rect.width() - 96.0).abs() < 0.1 =>
                    {
                        Some(rect.rect)
                    }
                    _ => None,
                })
                .expect("continuous line-number gutter");
            let pointer = egui::pos2(text.x + 30.0, text.y + 5.0);
            frame(
                &context,
                &mut tab,
                size,
                wheel(pointer, egui::vec2(-240.0, 0.0)),
            );
            let mut scrolled = Vec::new();
            for _ in 0..12 {
                scrolled = frame(&context, &mut tab, size, Vec::new());
            }
            assert_eq!(text_shape(&scrolled, "    1").pos, number);
            assert!(
                text_shape(&scrolled, &long_line).pos.x < text.x - 50.0,
                "diff text must move horizontally at {size:?}"
            );
            for shape in &scrolled {
                if let egui::Shape::Text(text) = &shape.shape
                    && text.galley.text().contains("scroll-row")
                {
                    assert!(
                        shape.clip_rect.left() >= gutter.right(),
                        "diff text must not overlap the fixed gutter"
                    );
                }
            }

            frame(
                &context,
                &mut tab,
                size,
                wheel(gutter.center(), egui::vec2(0.0, -180.0)),
            );
            for _ in 0..12 {
                scrolled = frame(&context, &mut tab, size, Vec::new());
            }
            let (line, text) = scrolled
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) => text
                        .galley
                        .text()
                        .strip_prefix(" scroll-row-")
                        .and_then(|line| line.parse::<usize>().ok())
                        .map(|line| (line, text)),
                    _ => None,
                })
                .expect("visible rows after vertical scrolling");
            assert!(line > 1, "wheel over the gutter must scroll vertically");
            let number_after = text_shape(&scrolled, &format!("{line:>5}"));
            assert!((number_after.pos.y - text.pos.y).abs() < 1.0);
            assert!((number_after.pos.x - number.x).abs() < 1.0);
        }
    }

    #[test]
    fn diff_rows_stay_compact_unwrapped_and_share_a_continuous_gutter() {
        use eframe::egui;

        fn collect(
            shape: &egui::Shape,
            lines: &mut Vec<(String, egui::Rect, usize)>,
            gutters: &mut Vec<egui::Rect>,
        ) {
            match shape {
                egui::Shape::Vec(shapes) => {
                    for shape in shapes {
                        collect(shape, lines, gutters);
                    }
                }
                egui::Shape::Text(text) if text.galley.text().contains("parity-row") => {
                    lines.push((
                        text.galley.text().to_owned(),
                        egui::Rect::from_min_size(text.pos, text.galley.size()),
                        text.galley.rows.len(),
                    ));
                }
                egui::Shape::Rect(rect)
                    if rect.fill == egui::Color32::from_rgb(240, 240, 240)
                        && (rect.rect.width() - 96.0).abs() < 0.1 =>
                {
                    gutters.push(rect.rect);
                }
                _ => {}
            }
        }

        let temp = TempRepository::new();
        let mut tab = RepoTab::new(Repository::open(&temp.path).unwrap());
        finish_operation(&mut tab);
        let long_line = format!("+parity-row-long {}", "unwrapped ".repeat(80));
        tab.set_diff(format!(
            "@@ -1,2 +1,3 @@\n parity-row-one\n parity-row-two\n{long_line}\n"
        ));
        for size in [egui::vec2(1440.0, 900.0), egui::vec2(800.0, 600.0)] {
            let context = egui::Context::default();
            context.set_fonts(super::gui_font_definitions().unwrap());
            let mut lines = Vec::new();
            let mut gutters = Vec::new();
            for _ in 0..3 {
                let mut output = context.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                        ..Default::default()
                    },
                    |ui| {
                        tab.ui(ui);
                    },
                );
                output.textures_delta.clear();
                lines.clear();
                gutters.clear();
                for shape in &output.shapes {
                    collect(&shape.shape, &mut lines, &mut gutters);
                }
            }
            assert_eq!(lines.len(), 3, "missing diff lines at {size:?}");
            for pair in lines.windows(2) {
                assert!(
                    (pair[1].1.top() - pair[0].1.top() - super::DIFF_ROW_HEIGHT).abs() < 0.5,
                    "diff rows must have no intervening gaps at {size:?}: {lines:?}"
                );
            }
            assert!(lines.iter().all(|(_, _, rows)| *rows == 1));
            let last = &lines[2].1;
            assert!(last.width() > size.x, "long lines must overflow, not wrap");
            assert!(
                gutters.iter().any(|gutter| {
                    gutter.top() <= lines[0].1.top()
                        && gutter.bottom() > last.bottom() + 50.0
                        && gutter.right() <= last.left()
                }),
                "line-number gutter must continue below the text at {size:?}"
            );
        }
    }

    #[test]
    fn visual_parity_layout_keeps_file_lists_beside_diff_and_commit() {
        use eframe::egui;

        fn text_rects(shapes: &[egui::epaint::ClippedShape]) -> Vec<(String, egui::Rect)> {
            fn collect(shape: &egui::Shape, texts: &mut Vec<(String, egui::Rect)>) {
                match shape {
                    egui::Shape::Vec(shapes) => {
                        for shape in shapes {
                            collect(shape, texts);
                        }
                    }
                    egui::Shape::Text(text) => texts.push((
                        text.galley.text().to_owned(),
                        egui::Rect::from_min_size(text.pos, text.galley.size()),
                    )),
                    _ => {}
                }
            }
            let mut texts = Vec::new();
            for shape in shapes {
                collect(&shape.shape, &mut texts);
            }
            texts
        }

        let temp = TempRepository::new();
        let mut tab = RepoTab::new(Repository::open(&temp.path).unwrap());
        finish_operation(&mut tab);
        for size in [
            egui::vec2(1440.0, 900.0),
            egui::vec2(1195.0, 764.0),
            egui::vec2(800.0, 600.0),
        ] {
            let context = egui::Context::default();
            context.set_fonts(super::gui_font_definitions().unwrap());
            super::configure_gui_style(&context);
            let render = |tab: &mut RepoTab, events: Vec<egui::Event>| {
                let mut output = context.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        tab.ui(ui);
                    },
                );
                output.textures_delta.clear();
                text_rects(&output.shapes)
            };
            // Panels and windows settle their auto-sized contents over the first frames.
            render(&mut tab, Vec::new());
            render(&mut tab, Vec::new());
            let texts = render(&mut tab, Vec::new());
            assert!(!texts.iter().any(|(text, _)| text == "Find"));
            let rect = |prefix: &str| {
                texts
                    .iter()
                    .find(|(text, _)| text.starts_with(prefix))
                    .unwrap_or_else(|| panic!("missing {prefix:?} at {size:?}"))
                    .1
            };
            let unstaged = rect("Unstaged Changes");
            let staged = rect("Staged Changes (Will Commit)");
            let commit = rect("Commit Message:");
            let diff = rect("Select a file to view changes.");
            assert!(unstaged.bottom() < staged.top());
            assert!(staged.right() < commit.left());
            assert!(staged.right() < diff.left());
            assert!(diff.bottom() < commit.top());
            assert!(commit.bottom() < size.y);
            for label in ["Stage", "Unstage", "Stage All"] {
                assert!(
                    (rect(label).center().y - rect("Stage").center().y).abs() < 1.0,
                    "{label} should share the first file-action row at {size:?}"
                );
            }
            for label in ["Unstage All", "Discard"] {
                let control = rect(label);
                assert!(
                    control.top() > rect("Stage").bottom(),
                    "{label} should use the second file-action row at {size:?}"
                );
                assert!(
                    (control.center().y - rect("Unstage All").center().y).abs() < 1.0,
                    "{label} should align within the second file-action row at {size:?}"
                );
            }
            assert!(
                !texts
                    .iter()
                    .any(|(text, _)| text.starts_with("Recent Commits"))
            );

            let path = PathBuf::from("a long directory name")
                .join(format!("{}.txt", "a long file name ".repeat(20)));
            let native_path = super::file_path_text(tab.repository.root(), &path, false);
            tab.selection = Some(super::Selection::File {
                path: path.clone(),
                staged: false,
                index_status: ' ',
            });
            tab.statuses = vec![git_gui_rust_core::FileStatus {
                path,
                index_status: ' ',
                worktree_status: 'M',
                is_submodule: false,
            }];
            tab.diff =
                "--- a/file\n+++ b/file\n@@ -1,2 +1,2 @@\n-old one\n+new one\n-old two\n+new two\n"
                    .to_owned();
            render(&mut tab, Vec::new());
            let texts = render(&mut tab, Vec::new());
            let header_rect = |label: &str| {
                texts
                    .iter()
                    .find(|(text, _)| text == label)
                    .unwrap_or_else(|| panic!("missing header label {label:?} at {size:?}"))
                    .1
            };
            let next = header_rect("Next Change");
            let previous = header_rect("Previous Change");
            let path = header_rect(&native_path);
            assert!(
                (path.center().y - header_rect("Unstaged Changes").center().y).abs() < 12.0,
                "the gold header must remain a compact row at the top of the diff at {size:?}"
            );
            assert!(
                header_rect("--- a/file").top() > path.bottom()
                    && header_rect("--- a/file").bottom() < header_rect("Commit Message:").top(),
                "the patch must remain visible between the header and commit area at {size:?}"
            );
            assert!(
                previous.right() < next.left() && next.right() < size.x,
                "change navigation must fit inside the gold header at {size:?}"
            );
            assert!(
                path.right() < previous.left()
                    && path.width() > 20.0
                    && (path.center().y - next.center().y).abs() < 1.0,
                "long paths must truncate before the navigation buttons at {size:?}"
            );
            for (position, expected_change) in [(next.center(), 1), (previous.center(), 0)] {
                render(
                    &mut tab,
                    vec![
                        egui::Event::PointerMoved(position),
                        egui::Event::PointerButton {
                            pos: position,
                            button: egui::PointerButton::Primary,
                            pressed: true,
                            modifiers: egui::Modifiers::NONE,
                        },
                        egui::Event::PointerButton {
                            pos: position,
                            button: egui::PointerButton::Primary,
                            pressed: false,
                            modifiers: egui::Modifiers::NONE,
                        },
                    ],
                );
                assert_eq!(
                    tab.selected_change, expected_change,
                    "header navigation must remain clickable at {size:?}"
                );
            }
            tab.selection = None;
            tab.statuses.clear();
            tab.diff.clear();
            tab.show_history = true;
            render(&mut tab, Vec::new());
            let texts = render(&mut tab, Vec::new());
            assert!(
                texts
                    .iter()
                    .any(|(text, _)| text.starts_with("Recent Commits"))
            );
            tab.show_history = false;
        }
    }

    #[test]
    fn file_list_selection_and_hover_highlights_span_the_row() {
        use eframe::egui;

        fn collect_shapes(
            shape: &egui::Shape,
            text_rect: &mut Option<egui::Rect>,
            selected_rects: &mut Vec<egui::Rect>,
            selection_color: egui::Color32,
        ) {
            match shape {
                egui::Shape::Vec(shapes) => {
                    for shape in shapes {
                        collect_shapes(shape, text_rect, selected_rects, selection_color);
                    }
                }
                egui::Shape::Text(text) if text.galley.text() == "sample.txt" => {
                    *text_rect = Some(egui::Rect::from_min_size(text.pos, text.galley.size()));
                }
                egui::Shape::Rect(rect) if rect.fill == selection_color => {
                    selected_rects.push(rect.rect);
                }
                _ => {}
            }
        }

        let temp = TempRepository::new();
        let mut tab = RepoTab::new(Repository::open(&temp.path).unwrap());
        let path = PathBuf::from("sample.txt");
        tab.statuses = vec![FileStatus {
            path: path.clone(),
            index_status: ' ',
            worktree_status: 'M',
            is_submodule: false,
        }];
        tab.selection = Some(super::Selection::File {
            path,
            staged: false,
            index_status: ' ',
        });
        tab.file_list_focus = Some(false);

        let context = egui::Context::default();
        context.set_fonts(super::gui_font_definitions().unwrap());
        super::configure_gui_style(&context);
        let mut actions = Vec::new();
        let mut output = context.run_ui(
            egui::RawInput {
                focused: true,
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(320.0, 140.0),
                )),
                ..Default::default()
            },
            |ui| {
                tab.show_file_list(ui, false, &mut actions);
            },
        );
        output.textures_delta.clear();

        let mut text_rect = None;
        let mut selected_rects = Vec::new();
        let selection_color = context
            .style_of(egui::Theme::Light)
            .visuals
            .selection
            .bg_fill;
        for shape in &output.shapes {
            collect_shapes(
                &shape.shape,
                &mut text_rect,
                &mut selected_rects,
                selection_color,
            );
        }
        let text_rect = text_rect.expect("file row text should be rendered");
        assert!(
            text_rect.left() < 64.0,
            "filenames must stay beside their icons, not centered across the row"
        );
        assert!(
            selected_rects.iter().any(|rect| {
                (rect.center().y - text_rect.center().y).abs() < 1.0
                    && rect.width() > text_rect.width() + 100.0
            }),
            "selected background should extend beyond the filename: {text_rect:?}, {selected_rects:?}"
        );

        tab.selection = None;
        let pointer = egui::pos2(300.0, text_rect.center().y);
        let mut output = context.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(320.0, 140.0),
                )),
                events: vec![egui::Event::PointerMoved(pointer)],
                ..Default::default()
            },
            |ui| {
                tab.show_file_list(ui, false, &mut actions);
            },
        );
        output.textures_delta.clear();
        let mut hover_rects = Vec::new();
        let hover_color = context
            .style_of(egui::Theme::Light)
            .visuals
            .widgets
            .hovered
            .bg_fill;
        let mut text_rect = None;
        for shape in &output.shapes {
            collect_shapes(&shape.shape, &mut text_rect, &mut hover_rects, hover_color);
        }
        let text_rect = text_rect.expect("file row text should be rendered while hovering");
        assert!(
            hover_rects.iter().any(|rect| {
                (rect.center().y - text_rect.center().y).abs() < 1.0
                    && rect.width() > text_rect.width() + 100.0
            }),
            "hover background should extend across blank row area"
        );
        let position = egui::pos2(240.0, text_rect.center().y);
        let mut output = context.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(320.0, 140.0),
                )),
                events: vec![
                    egui::Event::PointerMoved(position),
                    egui::Event::PointerButton {
                        pos: position,
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        modifiers: egui::Modifiers::NONE,
                    },
                    egui::Event::PointerButton {
                        pos: position,
                        button: egui::PointerButton::Primary,
                        pressed: false,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
                ..Default::default()
            },
            |ui| {
                tab.show_file_list(ui, false, &mut actions);
            },
        );
        output.textures_delta.clear();
        assert!(
            matches!(actions.as_slice(), [Action::SelectFile { path, staged: false, .. }]
                if path == Path::new("sample.txt")),
            "clicking blank row space must select the file exactly once"
        );
    }

    #[test]
    fn shift_file_selection_stages_all_selected_paths() {
        let temp = TempRepository::new();
        temp.git(["config", "user.name", "Rust Git GUI Test"]);
        temp.git(["config", "user.email", "rust-gui@example.invalid"]);
        for name in ["a.txt", "b.txt", "c.txt"] {
            fs::write(temp.path.join(name), "content\n").unwrap();
        }
        let mut tab = RepoTab::new(Repository::open(&temp.path).unwrap());
        finish_operation(&mut tab);
        tab.execute(Action::SelectFile {
            path: PathBuf::from("a.txt"),
            index_status: '?',
            staged: false,
        });
        tab.execute(Action::ExtendFileSelection {
            path: PathBuf::from("c.txt"),
            index_status: '?',
            staged: false,
            toggle: false,
        });
        assert_eq!(tab.selected_files.len(), 3);
        assert!(
            ["a.txt", "b.txt", "c.txt"]
                .iter()
                .all(|name| { tab.selected_files.contains(&(PathBuf::from(name), false)) })
        );

        tab.execute(Action::StageSelected(
            tab.selected_files
                .iter()
                .filter(|(_, staged)| !staged)
                .map(|(path, _)| path.clone())
                .collect(),
        ));
        finish_operation(&mut tab);
        let staged = tab.repository.status().unwrap();
        assert!(["a.txt", "b.txt", "c.txt"].iter().all(|name| {
            staged
                .iter()
                .any(|status| status.path == Path::new(name) && status.is_staged())
        }));
    }

    #[test]
    fn shift_change_selection_stages_selected_diff_lines() {
        let temp = TempRepository::new();
        temp.git(["config", "user.name", "Rust Git GUI Test"]);
        temp.git(["config", "user.email", "rust-gui@example.invalid"]);
        fs::write(temp.path.join("sample.txt"), "same\n").unwrap();
        temp.git(["add", "sample.txt"]);
        temp.git(["-c", "commit.gpgsign=false", "commit", "-qm", "base"]);
        fs::write(temp.path.join("sample.txt"), "same\nnew one\nnew two\n").unwrap();

        let repository = Repository::open(&temp.path).unwrap();
        let diff = repository.diff("sample.txt", false).unwrap();
        let lines = super::diff_change_lines(&super::diff_display_lines(&diff));
        assert!(lines.len() >= 2);
        let changes = lines[..2]
            .iter()
            .enumerate()
            .map(|(index, line)| (index, (*line).to_owned()))
            .collect::<Vec<_>>();

        let mut tab = RepoTab::new(repository);
        finish_operation(&mut tab);
        tab.execute(Action::SelectFile {
            path: PathBuf::from("sample.txt"),
            index_status: ' ',
            staged: false,
        });
        tab.select_change(0, 0, false);
        tab.select_change(1, 0, true);
        assert_eq!(
            tab.selected_changes(lines.len()).collect::<Vec<_>>(),
            vec![0, 1]
        );

        tab.execute(Action::ApplyLines {
            path: PathBuf::from("sample.txt"),
            changes,
            unstage: false,
        });
        finish_operation(&mut tab);
        let output = background_command("git")
            .args(["show", ":sample.txt"])
            .current_dir(&temp.path)
            .output()
            .unwrap();
        assert_eq!(
            String::from_utf8(output.stdout).unwrap(),
            "same\nnew one\nnew two\n"
        );
    }

    #[test]
    fn shift_change_selection_reverts_and_undoes_one_transaction() {
        let temp = TempRepository::new();
        temp.git(["config", "user.name", "Rust Git GUI Test"]);
        temp.git(["config", "user.email", "rust-gui@example.invalid"]);
        temp.git(["config", "core.autocrlf", "false"]);
        fs::write(
            temp.path.join("sample.txt"),
            "one\nold one\nold two\nfour\n",
        )
        .unwrap();
        temp.git(["add", "sample.txt"]);
        temp.git(["-c", "commit.gpgsign=false", "commit", "-qm", "base"]);
        let changed = "one\nnew one\nnew two\nfour\n";
        fs::write(temp.path.join("sample.txt"), changed).unwrap();

        let repository = Repository::open(&temp.path).unwrap();
        let diff = repository.diff("sample.txt", false).unwrap();
        let lines = super::diff_change_lines(&super::diff_display_lines(&diff));
        let changes = lines
            .iter()
            .enumerate()
            .map(|(index, line)| (index, (*line).to_owned()))
            .collect::<Vec<_>>();
        let mut tab = RepoTab::new(repository);
        finish_operation(&mut tab);
        tab.execute(Action::SelectFile {
            path: PathBuf::from("sample.txt"),
            index_status: ' ',
            staged: false,
        });
        tab.select_change(0, 0, false);
        tab.select_change(lines.len() - 1, 0, true);

        tab.execute(Action::AskRevertLines {
            path: PathBuf::from("sample.txt"),
            changes,
        });
        let Some(super::Confirmation::RevertLines { changes, .. }) = tab.confirmation.as_ref()
        else {
            panic!("expected one multi-line revert confirmation");
        };
        assert_eq!(changes.len(), lines.len());
        let confirmation = tab.confirmation.take().unwrap();
        tab.confirm(confirmation);
        finish_operation(&mut tab);
        assert_eq!(
            fs::read_to_string(temp.path.join("sample.txt")).unwrap(),
            "one\nold one\nold two\nfour\n"
        );
        assert!(tab.last_revert.is_some());

        tab.execute(Action::UndoLastRevert);
        finish_operation(&mut tab);
        assert_eq!(
            fs::read_to_string(temp.path.join("sample.txt")).unwrap(),
            changed
        );
    }

    #[test]
    fn file_list_paths_stay_unwrapped_and_scroll_horizontally() {
        use eframe::egui;

        fn frame(
            context: &egui::Context,
            tab: &mut RepoTab,
            staged: bool,
            events: Vec<egui::Event>,
        ) -> (Vec<egui::epaint::ClippedShape>, Vec<Action>) {
            let mut actions = Vec::new();
            let mut output = context.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(320.0, 180.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| {
                    tab.show_file_list(ui, staged, &mut actions);
                },
            );
            output.textures_delta.clear();
            (output.shapes, actions)
        }
        fn text<'a>(
            shapes: &'a [egui::epaint::ClippedShape],
            value: &str,
        ) -> &'a egui::epaint::TextShape {
            shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.text() == value => Some(text),
                    _ => None,
                })
                .unwrap_or_else(|| panic!("missing file row {value:?}"))
        }

        let temp = TempRepository::new();
        let mut tab = RepoTab::new(Repository::open(&temp.path).unwrap());
        finish_operation(&mut tab);
        let long_path = format!("{}.txt", "long directory name ".repeat(20));
        tab.statuses = [long_path.as_str(), "short.txt"]
            .into_iter()
            .map(|path| FileStatus {
                path: PathBuf::from(path),
                index_status: 'M',
                worktree_status: 'M',
                is_submodule: false,
            })
            .collect();
        for staged in [false, true] {
            let context = egui::Context::default();
            context.set_fonts(super::gui_font_definitions().unwrap());
            super::configure_gui_style(&context);
            frame(&context, &mut tab, staged, Vec::new());
            let (shapes, _) = frame(&context, &mut tab, staged, Vec::new());
            let long = text(&shapes, &long_path);
            let short = text(&shapes, "short.txt");
            assert_eq!(long.galley.rows.len(), 1, "long paths must not wrap");
            assert!(
                (long.pos.x - short.pos.x).abs() < 1.0,
                "short and long filenames must share the same left alignment"
            );
            assert!(
                long.galley.size().x > 320.0
                    && (short.pos.y - long.pos.y - short.galley.size().y - 2.0).abs() < 1.0,
                "file rows must retain compact, uniform spacing"
            );
            let original_x = long.pos.x;
            let short_y = short.pos.y;
            let pointer = egui::pos2(150.0, short.pos.y + 5.0);
            frame(
                &context,
                &mut tab,
                staged,
                vec![
                    egui::Event::PointerMoved(pointer),
                    egui::Event::MouseWheel {
                        unit: egui::MouseWheelUnit::Point,
                        delta: egui::vec2(-240.0, 0.0),
                        phase: egui::TouchPhase::Move,
                        source: egui::MouseWheelSource::Wheel,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            );
            let mut shapes = Vec::new();
            for _ in 0..12 {
                (shapes, _) = frame(&context, &mut tab, staged, Vec::new());
            }
            assert!(
                text(&shapes, &long_path).pos.x < original_x - 100.0,
                "horizontal wheel input must reveal the rest of long paths"
            );
            let position = egui::pos2(260.0, short_y + 5.0);
            let (_, actions) = frame(
                &context,
                &mut tab,
                staged,
                vec![
                    egui::Event::PointerMoved(position),
                    egui::Event::PointerButton {
                        pos: position,
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        modifiers: egui::Modifiers::NONE,
                    },
                    egui::Event::PointerButton {
                        pos: position,
                        button: egui::PointerButton::Primary,
                        pressed: false,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            );
            assert!(
                matches!(actions.as_slice(), [Action::SelectFile { path, staged: actual, .. }]
                    if path == Path::new("short.txt") && *actual == staged),
                "blank row space must remain selectable after horizontal scrolling"
            );
        }
    }

    #[test]
    fn branch_and_remote_menus_keep_interactive_controls_open() {
        use eframe::egui;

        fn frame(
            context: &egui::Context,
            app: &mut GitGuiApp,
            click: Option<egui::Pos2>,
        ) -> Vec<(String, egui::Rect)> {
            fn collect(shape: &egui::Shape, texts: &mut Vec<(String, egui::Rect)>) {
                match shape {
                    egui::Shape::Vec(shapes) => {
                        for shape in shapes {
                            collect(shape, texts);
                        }
                    }
                    egui::Shape::Text(text) => texts.push((
                        text.galley.text().to_owned(),
                        egui::Rect::from_min_size(text.pos, text.galley.size()),
                    )),
                    _ => {}
                }
            }
            let events = click.map_or_else(Vec::new, |pos| {
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        modifiers: egui::Modifiers::NONE,
                    },
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed: false,
                        modifiers: egui::Modifiers::NONE,
                    },
                ]
            });
            let mut output = context.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1440.0, 900.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| app.ui(ui),
            );
            output.textures_delta.clear();
            let mut texts = Vec::new();
            for shape in output.shapes {
                collect(&shape.shape, &mut texts);
            }
            texts
        }
        fn position(texts: &[(String, egui::Rect)], label: &str) -> egui::Pos2 {
            texts
                .iter()
                .find(|(text, _)| text == label)
                .unwrap_or_else(|| panic!("missing {label:?}: {texts:?}"))
                .1
                .center()
        }

        let temp = TempRepository::new();
        let mut app = GitGuiApp::new(Repository::open(&temp.path).unwrap());
        finish_operation(&mut app.tabs[0]);
        app.tabs[0].branches = vec!["main".to_owned(), "feature".to_owned()];
        app.tabs[0].selected_branch = "main".to_owned();
        app.tabs[0].branches_receiver = None;
        let context = egui::Context::default();
        context.set_fonts(super::gui_font_definitions().unwrap());
        super::configure_gui_style(&context);
        for _ in 0..3 {
            frame(&context, &mut app, None);
        }
        let texts = frame(&context, &mut app, None);
        frame(&context, &mut app, Some(position(&texts, "Branch")));
        let texts = frame(&context, &mut app, None);
        frame(&context, &mut app, Some(position(&texts, "main")));
        let texts = frame(&context, &mut app, None);
        frame(&context, &mut app, Some(position(&texts, "feature")));
        let texts = frame(&context, &mut app, None);
        assert_eq!(app.tabs[0].selected_branch, "feature");
        frame(
            &context,
            &mut app,
            Some(position(&texts, "New branch name")),
        );
        let texts = frame(&context, &mut app, None);
        assert!(
            texts.iter().any(|(text, _)| text == "Create & Switch"),
            "clicking the branch name field must not dismiss the menu"
        );
        let mut output = context.run_ui(
            egui::RawInput {
                events: vec![egui::Event::Text("topic".to_owned())],
                ..Default::default()
            },
            |ui| app.ui(ui),
        );
        output.textures_delta.clear();
        assert_eq!(app.tabs[0].branch_name, "topic");
        let texts = frame(&context, &mut app, None);
        frame(&context, &mut app, Some(position(&texts, "Refresh")));
        let texts = frame(&context, &mut app, None);
        assert!(!texts.iter().any(|(text, _)| text == "Create & Switch"));
        finish_operation(&mut app.tabs[0]);

        app.tabs[0].remotes = vec!["origin".to_owned(), "backup".to_owned()];
        app.tabs[0].selected_remote = "origin".to_owned();
        let texts = frame(&context, &mut app, None);
        frame(&context, &mut app, Some(position(&texts, "Remote")));
        let texts = frame(&context, &mut app, None);
        frame(&context, &mut app, Some(position(&texts, "origin")));
        let texts = frame(&context, &mut app, None);
        frame(&context, &mut app, Some(position(&texts, "backup")));
        let texts = frame(&context, &mut app, None);
        assert_eq!(app.tabs[0].selected_remote, "backup");
        let prune = app.tabs[0].prune_on_fetch;
        frame(&context, &mut app, Some(position(&texts, "Prune")));
        let texts = frame(&context, &mut app, None);
        assert_ne!(app.tabs[0].prune_on_fetch, prune);
        assert!(texts.iter().any(|(text, _)| text == "Fetch"));
        frame(&context, &mut app, Some(egui::pos2(1400.0, 400.0)));
        let texts = frame(&context, &mut app, None);
        assert!(!texts.iter().any(|(text, _)| text == "Fetch"));

        frame(&context, &mut app, Some(position(&texts, "Repository")));
        let texts = frame(&context, &mut app, None);
        assert!(texts.iter().any(|(text, _)| text == "Explore Working Copy"));
        #[cfg(windows)]
        assert!(texts.iter().any(|(text, _)| text == "Git Bash"));
        assert!(
            texts
                .iter()
                .any(|(text, _)| text.starts_with("Visualize ") && text.ends_with("'s History"))
        );
        assert!(
            texts
                .iter()
                .any(|(text, _)| text == "Visualize All Branch History")
        );
        frame(
            &context,
            &mut app,
            Some(position(&texts, "Repository path")),
        );
        let mut output = context.run_ui(
            egui::RawInput {
                events: vec![egui::Event::Text("keep path draft".to_owned())],
                ..Default::default()
            },
            |ui| app.ui(ui),
        );
        output.textures_delta.clear();
        let texts = frame(&context, &mut app, None);
        assert_eq!(app.open_path, "keep path draft");
        assert!(
            texts.iter().any(|(text, _)| text == "Open Repository"),
            "editing the repository path must keep the menu open"
        );
        frame(&context, &mut app, Some(egui::pos2(1400.0, 400.0)));
        let texts = frame(&context, &mut app, None);
        assert!(!texts.iter().any(|(text, _)| text == "Open Repository"));

        let active_tab = app.active_tab;
        app.tabs[active_tab].commit_message = "keep commit draft".to_owned();
        frame(&context, &mut app, Some(position(&texts, "Tabs")));
        let texts = frame(&context, &mut app, None);
        let story = texts
            .iter()
            .rev()
            .find(|(text, _)| text == "Story")
            .unwrap()
            .1
            .center();
        frame(&context, &mut app, Some(story));
        frame(&context, &mut app, None);
        assert_eq!(app.tab_grouping, super::TabGrouping::Story);
        for (mode, label) in [
            (super::TabGrouping::None, "None"),
            (super::TabGrouping::Repository, "Repository"),
            (super::TabGrouping::Story, "Story"),
        ] {
            let texts = frame(&context, &mut app, None);
            frame(&context, &mut app, Some(position(&texts, "Tabs")));
            let texts = frame(&context, &mut app, None);
            let choice = texts
                .iter()
                .rev()
                .find(|(text, _)| text == label)
                .unwrap()
                .1
                .center();
            frame(&context, &mut app, Some(choice));
            let texts = frame(&context, &mut app, None);
            assert_eq!(app.tab_grouping, mode);
            assert!(!texts.iter().any(|(text, _)| text == "Group by"));
            assert_eq!(app.active_tab, active_tab);
            assert_eq!(app.tabs[active_tab].commit_message, "keep commit draft");
        }
    }

    #[test]
    fn remote_branch_deletion_confirmation_uses_merged_into_policy() {
        let temp = TempRepository::new();
        let mut tab = RepoTab::new(Repository::open(&temp.path).unwrap());
        tab.branches = vec!["main".to_owned(), "release".to_owned()];
        tab.head = "main".to_owned();
        tab.selected_remote = "origin".to_owned();
        tab.delete_remote_merge_check = true;
        tab.delete_remote_merged_into = Some("release".to_owned());

        tab.execute(Action::AskDeleteRemoteBranches(vec![
            "refs/remotes/origin/feature".to_owned(),
        ]));
        assert!(matches!(
            tab.confirmation,
            Some(super::Confirmation::DeleteRemoteBranches {
                ref merged_into,
                ref remote,
                ..
            }) if merged_into.as_deref() == Some("release") && remote == "origin"
        ));

        tab.confirmation = None;
        tab.delete_remote_merge_check = false;
        tab.execute(Action::AskDeleteRemoteBranches(vec![
            "refs/remotes/origin/feature".to_owned(),
        ]));
        assert!(matches!(
            tab.confirmation,
            Some(super::Confirmation::DeleteRemoteBranches {
                merged_into: None,
                ..
            })
        ));
    }

    #[test]
    fn repository_toolbar_stays_inside_normal_and_compact_windows() {
        use eframe::egui;

        fn wheel(pointer: egui::Pos2, delta: f32) -> Vec<egui::Event> {
            vec![
                egui::Event::PointerMoved(pointer),
                egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: egui::vec2(delta, 0.0),
                    phase: egui::TouchPhase::Move,
                    source: egui::MouseWheelSource::Wheel,
                    modifiers: egui::Modifiers::NONE,
                },
            ]
        }

        fn text_rects(shapes: &[egui::epaint::ClippedShape]) -> Vec<(String, egui::Rect)> {
            fn collect(shape: &egui::Shape, texts: &mut Vec<(String, egui::Rect)>) {
                match shape {
                    egui::Shape::Vec(shapes) => {
                        for shape in shapes {
                            collect(shape, texts);
                        }
                    }
                    egui::Shape::Text(text) => texts.push((
                        text.galley.text().to_owned(),
                        egui::Rect::from_min_size(text.pos, text.galley.size()),
                    )),
                    _ => {}
                }
            }
            let mut texts = Vec::new();
            for shape in shapes {
                collect(&shape.shape, &mut texts);
            }
            texts
        }

        let temp = TempRepository::new();
        let repository_path = temp
            .path
            .join("long-repository-directory-".repeat(4))
            .join("repo");
        temp.git(["init", "-q", repository_path.to_str().unwrap()]);
        let mut app = GitGuiApp::new(Repository::open(&repository_path).unwrap());
        finish_operation(&mut app.tabs[0]);
        fn frame(
            context: &egui::Context,
            app: &mut GitGuiApp,
            size: egui::Vec2,
            click: Option<egui::Pos2>,
        ) -> Vec<(String, egui::Rect)> {
            let events = click.map_or_else(Vec::new, |pos| {
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        modifiers: egui::Modifiers::NONE,
                    },
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed: false,
                        modifiers: egui::Modifiers::NONE,
                    },
                ]
            });
            frame_with_events(context, app, size, events)
        }

        fn frame_with_events(
            context: &egui::Context,
            app: &mut GitGuiApp,
            size: egui::Vec2,
            events: Vec<egui::Event>,
        ) -> Vec<(String, egui::Rect)> {
            let mut output = context.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                    events,
                    ..Default::default()
                },
                |ui| app.ui(ui),
            );
            output.textures_delta.clear();
            text_rects(&output.shapes)
        }

        let additional_repositories: Vec<_> = (0..4).map(|_| TempRepository::new()).collect();
        for repository in &additional_repositories {
            let mut tab = RepoTab::new(Repository::open(&repository.path).unwrap());
            finish_operation(&mut tab);
            app.tabs.push(tab);
        }
        let context = egui::Context::default();
        context.set_fonts(super::gui_font_definitions().unwrap());
        super::configure_gui_style(&context);
        context.all_styles_mut(|style| style.animation_time = 0.0);
        for size in [
            egui::vec2(1440.0, 900.0),
            egui::vec2(1195.0, 764.0),
            egui::vec2(800.0, 600.0),
        ] {
            app.tab_grouping = super::TabGrouping::None;
            let mut texts = Vec::new();
            for _ in 0..3 {
                texts = frame(&context, &mut app, size, None);
            }
            let rect = |label: &str| {
                texts
                    .iter()
                    .find(|(text, _)| text == label)
                    .unwrap_or_else(|| panic!("missing {label:?} at {size:?}: {texts:?}"))
                    .1
            };
            for label in ["Repository", "Tabs", "+", "-", "Rescan All"] {
                assert!(rect(label).right() <= size.x, "{label} clipped at {size:?}");
                assert!(
                    (rect(label).center().y - rect("Repository").center().y).abs() < 4.0,
                    "{label} must stay on the tab strip at {size:?}"
                );
            }
            assert!(
                rect("Tabs").right() < rect("+").left()
                    && rect("+").right() < rect("-").left()
                    && rect("-").right() < rect("Rescan All").left(),
                "shared controls must follow the Tcl order at {size:?}"
            );
            let tab_label =
                super::repository_tab_label(app.tabs[0].repository.root(), &app.tabs[0].head);
            let tab = rect(&tab_label);
            assert!(
                (rect("Repository").top() - rect("Tabs").top()).abs() < 1.0,
                "shared controls must stay on the tab strip at {size:?}"
            );
            assert!(
                tab.left() > rect("Repository").right()
                    && tab.right() < rect("Tabs").left()
                    && (tab.top() - rect("Tabs").top()).abs() < 12.0,
                "tabs must fit between the shared controls at {size:?}"
            );
            assert!(tab.bottom() < 40.0, "the tab strip must stay compact");
            let repository_heading = rect(&format!(
                "Repository: {}",
                app.tabs[0].repository.root().display()
            ));
            let branch_heading = rect(&format!("Current Branch: {}", app.tabs[0].head));
            assert!(
                repository_heading.height() <= 23.0
                    && repository_heading.right() < size.x
                    && repository_heading.top() > tab.bottom(),
                "long repository paths must stay on a single bounded row at {size:?}"
            );
            assert!(
                branch_heading.top() > repository_heading.bottom()
                    && branch_heading.left() < rect("Story").left(),
                "the current branch must lead the controls below the repository path at {size:?}"
            );
            for label in [
                "Story",
                "Tools",
                "Remote",
                "Branch",
                "History...",
                "Worktrees...",
            ] {
                assert!(
                    rect(label).right() < size.x
                        && (rect(label).center().y - branch_heading.center().y).abs() < 4.0,
                    "{label} must remain on the compact branch-control row at {size:?}"
                );
            }
            assert!(
                !texts.iter().any(|(text, _)| {
                    matches!(
                        text.as_str(),
                        "Open Repository" | "Choose Repositories..." | "Repository path"
                    )
                }),
                "repository-opening controls must not consume a separate header row"
            );
            let action_button_centers = ["Rescan", "Stage Changed", "Sign Off", "Commit", "Push"]
                .map(|label| rect(label).center().x);
            assert!(
                action_button_centers
                    .iter()
                    .all(|center| (*center - action_button_centers[0]).abs() < 1.0),
                "commit action buttons should share a center at {size:?}"
            );
            assert!(
                rect("Stage Changed").bottom() < rect("Sign Off").top()
                    && rect("Sign Off").bottom() < rect("Commit").top(),
                "Sign Off must sit between Stage Changed and Commit at {size:?}"
            );
            assert!(
                rect("Rescan").top() > rect("Commit Message:").bottom()
                    && (rect("Rescan").top() - rect("Describe your changes").top()).abs() < 6.0,
                "the action stack must begin below the header, alongside the editor at {size:?}"
            );
            assert!(
                rect("Push").bottom() < size.y,
                "the commit action stack must remain visible at {size:?}"
            );
            if size.x >= 1190.0 {
                assert!(
                    (rect("Remote").center().y - rect("Worktrees...").center().y).abs() < 4.0,
                    "Remote menu should share the toolbar row at {size:?}"
                );
            }
            assert!(
                rect("Amend Last Commit").left() > rect("Commit Message:").right() + 50.0,
                "amend checkbox should align to the right of the commit header at {size:?}"
            );

            let position = |texts: &[(String, egui::Rect)], label: &str| {
                texts
                    .iter()
                    .find(|(text, _)| text == label)
                    .unwrap_or_else(|| panic!("missing {label:?} at {size:?}: {texts:?}"))
                    .1
                    .center()
            };
            frame(&context, &mut app, size, Some(position(&texts, "-")));
            assert!(
                frame(&context, &mut app, size, None)
                    .iter()
                    .any(|(text, _)| text == &tab_label),
                "group controls must not hide ungrouped tabs"
            );
            app.tab_grouping = super::TabGrouping::Story;
            for (index, tab) in app.tabs.iter_mut().enumerate() {
                tab.story_id = (index < 4).then(|| format!("{}", index / 2 + 1));
                tab.commit_message = format!("draft {index}");
            }
            app.active_tab = 1;
            let grouped_labels: Vec<_> = app.tabs[..4]
                .iter()
                .map(|tab| {
                    format!(
                        "{} | {}",
                        tab.story_id.as_ref().unwrap(),
                        super::repository_tab_label(tab.repository.root(), &tab.head)
                    )
                })
                .collect();
            let unassigned_label =
                super::repository_tab_label(app.tabs[4].repository.root(), &app.tabs[4].head);
            let texts = frame(&context, &mut app, size, None);
            assert!(
                texts.iter().any(|(text, _)| grouped_labels.contains(text))
                    && texts.iter().all(|(text, rect)| {
                        !grouped_labels.contains(text) || rect.bottom() < 40.0
                    }),
                "expanded story groups must share one compact tab row at {size:?}"
            );
            frame(&context, &mut app, size, Some(position(&texts, "-")));
            let texts = frame(&context, &mut app, size, None);
            assert!(
                grouped_labels
                    .iter()
                    .all(|label| !texts.iter().any(|(text, _)| text == label)),
                "Collapse All must collapse every story group at {size:?}"
            );
            assert!(
                texts.iter().any(|(text, _)| text == &unassigned_label),
                "unassigned repositories must remain visible"
            );
            for label in ["1 (+1)", "2 (+1)"] {
                assert!(
                    position(&texts, label).y < 40.0,
                    "collapsed groups must retain representative tabs on the strip"
                );
            }
            assert_eq!(app.active_tab, 1, "collapsing must not switch repositories");
            frame(&context, &mut app, size, Some(position(&texts, "2 (+1)")));
            assert_eq!(
                app.active_tab, 2,
                "representative tabs must remain selectable"
            );
            let mut texts = frame(&context, &mut app, size, None);
            let pointer = egui::pos2(
                (position(&texts, "Repository").x + position(&texts, "Tabs").x) / 2.0,
                position(&texts, "Tabs").y,
            );
            frame_with_events(&context, &mut app, size, wheel(pointer, 3000.0));
            for _ in 0..12 {
                texts = frame(&context, &mut app, size, None);
            }
            frame(&context, &mut app, size, Some(position(&texts, "1 (+1)")));
            assert_eq!(
                app.active_tab, 1,
                "returning to a collapsed group must restore its last selected repository"
            );
            let texts = frame(&context, &mut app, size, None);
            let group_control = |texts: &[(String, egui::Rect)], glyph: &str| {
                let left = position(texts, "Repository").x + 40.0;
                let right = position(texts, "Tabs").x - 20.0;
                texts
                    .iter()
                    .find(|(text, rect)| {
                        text == glyph && rect.center().x > left && rect.center().x < right
                    })
                    .unwrap_or_else(|| panic!("missing visible group control {glyph} at {size:?}"))
                    .1
                    .center()
            };
            let control = group_control(&texts, "+");
            let expanded_story = if control.x < position(&texts, "1 (+1)").x {
                "1"
            } else {
                "2"
            };
            let other_story = if expanded_story == "1" { "2" } else { "1" };
            frame(&context, &mut app, size, Some(control));
            let texts = frame(&context, &mut app, size, None);
            assert!(
                super::tab_group_state(
                    &context,
                    &super::TabGroupKey::Story(expanded_story.to_owned())
                )
                .is_open()
                    && !super::tab_group_state(
                        &context,
                        &super::TabGroupKey::Story(other_story.to_owned())
                    )
                    .is_open()
                    && texts
                        .iter()
                        .any(|(text, _)| text.starts_with(&format!("{expanded_story} | "))),
                "a group's control must expand only that story at {size:?}"
            );
            app.active_tab = 1;
            frame(&context, &mut app, size, Some(position(&texts, "+")));
            let mut texts = frame(&context, &mut app, size, None);
            let mut seen_tabs = std::collections::HashSet::new();
            for delta in [3000.0, -600.0, -600.0, -600.0, -600.0, -600.0] {
                let pointer = egui::pos2(
                    (position(&texts, "Repository").x + position(&texts, "Tabs").x) / 2.0,
                    position(&texts, "Tabs").y,
                );
                frame_with_events(&context, &mut app, size, wheel(pointer, delta));
                for _ in 0..12 {
                    texts = frame(&context, &mut app, size, None);
                }
                for (text, rect) in &texts {
                    if grouped_labels.contains(text) {
                        assert!(rect.bottom() < 40.0, "grouped tabs must stay on one row");
                        seen_tabs.insert(text.clone());
                    }
                }
            }
            assert!(
                grouped_labels.iter().all(|label| seen_tabs.contains(label)),
                "Expand All and horizontal scrolling must expose every grouped tab at {size:?}"
            );
            assert_eq!(app.active_tab, 1);
            assert_eq!(app.tabs.len(), 5);
            for (index, tab) in app.tabs.iter().enumerate() {
                assert_eq!(tab.commit_message, format!("draft {index}"));
            }
            app.tabs[1].commit_message.clear();
            let rescans_before = app.rescan_counts.menu_all;
            frame(
                &context,
                &mut app,
                size,
                Some(position(&texts, "Rescan All")),
            );
            assert_eq!(app.rescan_counts.menu_all, rescans_before + 1);
            for tab in &mut app.tabs {
                finish_operation(tab);
                tab.commit_message.clear();
            }
            app.active_tab = 0;
        }
    }

    #[test]
    fn diff_search_bar_opens_with_ctrl_f_and_closes_with_escape() {
        use eframe::egui;

        fn texts(shape: &egui::Shape, output: &mut Vec<(String, egui::Rect)>) {
            match shape {
                egui::Shape::Vec(shapes) => {
                    for shape in shapes {
                        texts(shape, output);
                    }
                }
                egui::Shape::Text(text) => output.push((
                    text.galley.text().to_owned(),
                    egui::Rect::from_min_size(text.pos, text.galley.size()),
                )),
                _ => {}
            }
        }

        let temp = TempRepository::new();
        let mut tab = RepoTab::new(Repository::open(&temp.path).unwrap());
        finish_operation(&mut tab);
        tab.diff = " search-row\n".repeat(100);
        for size in [
            egui::vec2(1440.0, 900.0),
            egui::vec2(1195.0, 764.0),
            egui::vec2(800.0, 600.0),
        ] {
            let context = egui::Context::default();
            context.set_fonts(super::gui_font_definitions().unwrap());
            super::configure_gui_style(&context);
            let run_frame = |tab: &mut RepoTab, events| {
                let mut output = context.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        tab.ui(ui);
                    },
                );
                output.textures_delta.clear();
                let mut rendered = Vec::new();
                for shape in output.shapes {
                    texts(&shape.shape, &mut rendered);
                }
                rendered
            };
            let rect = |rendered: &[(String, egui::Rect)], label: &str| {
                rendered
                    .iter()
                    .find(|(text, _)| text == label)
                    .unwrap_or_else(|| panic!("missing {label:?} at {size:?}"))
                    .1
            };
            assert!(!tab.search_open);
            run_frame(&mut tab, Vec::new());
            let rendered = run_frame(&mut tab, Vec::new());
            let diff_top = rect(&rendered, " search-row").top();
            let ctrl = egui::Modifiers::CTRL;
            run_frame(
                &mut tab,
                vec![
                    egui::Event::ModifiersChanged(ctrl),
                    egui::Event::Key {
                        key: egui::Key::F,
                        physical_key: Some(egui::Key::F),
                        pressed: true,
                        repeat: false,
                        modifiers: ctrl,
                    },
                ],
            );
            assert!(tab.search_open);
            let rendered = run_frame(&mut tab, Vec::new());
            let find = rect(&rendered, "Find");
            let first_row = rect(&rendered, " search-row");
            assert!(
                (first_row.top() - diff_top).abs() < 1.0,
                "opening Find must not displace the top diff row at {size:?}"
            );
            assert!(
                find.top() > first_row.bottom()
                    && find.bottom() < rect(&rendered, "Commit Message:").top(),
                "Find must sit below the diff, above the commit area at {size:?}"
            );
            for label in [
                "Search diff",
                "Previous Match",
                "Next Match",
                "Case-insensitive",
            ] {
                let control = rect(&rendered, label);
                assert!(
                    (control.center().y - find.center().y).abs() < 2.0 && control.right() < size.x,
                    "search controls must fit one row at {size:?}: {label}"
                );
            }

            run_frame(&mut tab, vec![egui::Event::Text("row".to_owned())]);
            let rendered = run_frame(&mut tab, Vec::new());
            assert_eq!(tab.search.match_rows.len(), 100);
            for (label, expected_match) in [("Next Match", 1), ("Previous Match", 0)] {
                let pos = rect(&rendered, label).center();
                run_frame(
                    &mut tab,
                    vec![
                        egui::Event::PointerMoved(pos),
                        egui::Event::PointerButton {
                            pos,
                            button: egui::PointerButton::Primary,
                            pressed: true,
                            modifiers: egui::Modifiers::NONE,
                        },
                        egui::Event::PointerButton {
                            pos,
                            button: egui::PointerButton::Primary,
                            pressed: false,
                            modifiers: egui::Modifiers::NONE,
                        },
                    ],
                );
                assert_eq!(tab.search.selected_match, expected_match);
            }

            run_frame(
                &mut tab,
                vec![
                    egui::Event::ModifiersChanged(egui::Modifiers::default()),
                    egui::Event::Key {
                        key: egui::Key::Escape,
                        physical_key: Some(egui::Key::Escape),
                        pressed: true,
                        repeat: false,
                        modifiers: egui::Modifiers::default(),
                    },
                ],
            );
            assert!(!tab.search_open);
            assert!(
                !run_frame(&mut tab, Vec::new())
                    .iter()
                    .any(|(text, _)| text == "Find")
            );
            tab.search.query.clear();
        }
    }

    #[test]
    fn file_list_auto_size_favors_populated_list_and_keeps_three_rows_visible() {
        let split = file_list_split(500.0, 6, 0, 20.0, 24.0);
        assert!(split.default_height > 250.0);
        assert!(500.0 - split.default_height >= 84.0);
        assert!(split.default_height <= split.max_height);

        let empty = file_list_split(500.0, 0, 0, 20.0, 24.0);
        assert_eq!(empty.default_height, 250.0);
        assert!(empty.min_height >= 100.0);
    }

    #[test]
    fn file_column_auto_size_tracks_long_names_with_resizable_bounds() {
        let short_name = file_column_size(1000.0, 100.0);
        assert_eq!(short_name.default_width, 300.0);
        assert_eq!(short_name.min_width, 300.0);
        assert_eq!(short_name.max_width, 400.0);

        let long_name = file_column_size(1000.0, 360.0);
        assert_eq!(long_name.default_width, 392.0);
        assert_eq!(file_column_size(1000.0, 900.0).default_width, 400.0);
        assert_eq!(file_column_size(400.0, 0.0).default_width, 160.0);
    }

    #[test]
    fn ado_file_urls_and_tcl_shortcuts_and_tab_actions_work() {
        use eframe::egui;

        assert_eq!(
            super::ado_file_web_url(
                "https://dev.azure.com/org/proj/_git/repo",
                "t/192672-fix",
                Some("0123456789abcdef0123456789abcdef01234567"),
                Path::new("dir/file name.rs"),
            ),
            Some(
                "https://dev.azure.com/org/proj/_git/repo?path=%2Fdir%2Ffile%20name.rs&version=GBt%2F192672-fix&_a=contents"
                    .to_owned()
            )
        );
        assert_eq!(
            super::ado_file_web_url(
                "https://dev.azure.com/org/proj/_git/repo",
                "HEAD (0123456)",
                Some("0123456789abcdef0123456789abcdef01234567"),
                Path::new("src\\main.rs"),
            ),
            Some(
                "https://dev.azure.com/org/proj/_git/repo?path=%2Fsrc%2Fmain.rs&version=GC0123456789abcdef0123456789abcdef01234567&_a=contents"
                    .to_owned()
            )
        );

        let first = TempRepository::new();
        let second = TempRepository::new();
        let mut app = GitGuiApp::empty(None);
        app.add_repository(Repository::open(&first.path).unwrap());
        app.add_repository(Repository::open(&second.path).unwrap());
        finish_operation(&mut app.tabs[0]);
        finish_operation(&mut app.tabs[1]);
        assert_eq!(app.active_tab, 0);

        let context = egui::Context::default();
        let ctrl = egui::Modifiers::CTRL;
        let mut output = context.run_ui(
            egui::RawInput {
                events: vec![
                    egui::Event::ModifiersChanged(ctrl),
                    egui::Event::Key {
                        key: egui::Key::Tab,
                        physical_key: Some(egui::Key::Tab),
                        pressed: true,
                        repeat: false,
                        modifiers: ctrl,
                    },
                ],
                ..Default::default()
            },
            |ui| app.ui(ui),
        );
        output.textures_delta.clear();
        assert_eq!(app.active_tab, 1);

        let ctrl_shift = egui::Modifiers::CTRL | egui::Modifiers::SHIFT;
        let mut output = context.run_ui(
            egui::RawInput {
                events: vec![
                    egui::Event::ModifiersChanged(ctrl_shift),
                    egui::Event::Key {
                        key: egui::Key::Tab,
                        physical_key: Some(egui::Key::Tab),
                        pressed: true,
                        repeat: false,
                        modifiers: ctrl_shift,
                    },
                ],
                ..Default::default()
            },
            |ui| app.ui(ui),
        );
        output.textures_delta.clear();
        assert_eq!(app.active_tab, 0);

        app.close_tab(0);
        assert_eq!(app.tabs.len(), 1);
        assert_eq!(app.tabs[0].repository.root(), second.path.as_path());
    }

    #[test]
    fn tab_reorder_keeps_active_repository_and_persists_order() {
        let first = TempRepository::new();
        let second = TempRepository::new();
        let third = TempRepository::new();
        let session_path = std::env::temp_dir().join(format!(
            "git-gui-rust-reorder-{}-{}.json",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let mut app = GitGuiApp::empty(Some(session_path.clone()));
        app.add_repository(Repository::open(&first.path).unwrap());
        app.add_repository(Repository::open(&second.path).unwrap());
        app.add_repository(Repository::open(&third.path).unwrap());
        app.active_tab = 1;

        app.reorder_tab(1, 2);
        assert_eq!(app.tabs[0].repository.root(), first.path.as_path());
        assert_eq!(app.tabs[1].repository.root(), third.path.as_path());
        assert_eq!(app.tabs[2].repository.root(), second.path.as_path());
        assert_eq!(app.active_tab, 2);

        let saved = read_session_file(&session_path).unwrap().unwrap();
        assert_eq!(
            saved.repositories,
            app.tabs
                .iter()
                .map(|tab| tab.repository.root().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
        );
        assert_eq!(
            saved.active_repository,
            app.tabs[app.active_tab]
                .repository
                .root()
                .to_string_lossy()
                .into_owned()
        );
        fs::remove_file(session_path).unwrap();
    }

    #[test]
    fn clicking_file_list_icon_stages_or_unstages_immediately() {
        use eframe::egui;

        let temp = TempRepository::new();
        let mut tab = RepoTab::new(Repository::open(&temp.path).unwrap());
        finish_operation(&mut tab);
        let path = PathBuf::from("sample.txt");
        tab.statuses = vec![FileStatus {
            path: path.clone(),
            index_status: ' ',
            worktree_status: 'M',
            is_submodule: false,
        }];

        let context = egui::Context::default();
        context.set_fonts(super::gui_font_definitions().unwrap());
        super::configure_gui_style(&context);
        let mut actions = Vec::new();
        let mut output = context.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(320.0, 140.0),
                )),
                ..Default::default()
            },
            |ui| {
                tab.show_file_list(ui, false, &mut actions);
            },
        );
        output.textures_delta.clear();

        let icon_pos = egui::pos2(12.0, 38.0);
        let mut output = context.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(320.0, 140.0),
                )),
                events: vec![
                    egui::Event::PointerMoved(icon_pos),
                    egui::Event::PointerButton {
                        pos: icon_pos,
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        modifiers: egui::Modifiers::NONE,
                    },
                    egui::Event::PointerButton {
                        pos: icon_pos,
                        button: egui::PointerButton::Primary,
                        pressed: false,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
                ..Default::default()
            },
            |ui| {
                tab.show_file_list(ui, false, &mut actions);
            },
        );
        output.textures_delta.clear();
        assert!(
            actions
                .iter()
                .any(|action| matches!(action, Action::Stage(staged_path) if staged_path == &path)),
            "clicking the unstaged file icon should emit Action::Stage"
        );
    }

    fn finish_operation(tab: &mut RepoTab) -> bool {
        let outcome = tab
            .operation_receiver
            .take()
            .expect("a Git operation should be running")
            .recv_timeout(Duration::from_secs(20))
            .unwrap();
        tab.apply_operation_outcome(outcome)
    }

    struct TempRepository {
        path: PathBuf,
    }

    impl TempRepository {
        fn new() -> Self {
            let unique = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let path = std::env::temp_dir()
                .join(format!("git-gui-rust-tabs-{}-{unique}", std::process::id()));
            fs::create_dir(&path).unwrap();
            let output = background_command("git")
                .args(["init", "-q"])
                .current_dir(&path)
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "git init failed: {}",
                String::from_utf8_lossy(&output.stderr)
            );
            Self { path }
        }

        fn git<const N: usize>(&self, args: [&str; N]) {
            let output = background_command("git")
                .args(args)
                .current_dir(&self.path)
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "git command failed: {}",
                String::from_utf8_lossy(&output.stderr)
            );
        }
    }

    impl Drop for TempRepository {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }
}
