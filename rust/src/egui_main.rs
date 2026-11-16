#![cfg_attr(windows, windows_subsystem = "windows")]

use eframe::egui;
use git_gui_rust_core::{
    CommitSummary, ConflictSide, DiffOptions, FileStatus, MergeResult, Repository,
    RepositorySnapshot, UpstreamStatus, WorktreeInfo, background_command,
};
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;
use std::time::{Duration, Instant};

const SESSION_VERSION: u32 = 3;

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
    expanded_worktrees: Vec<String>,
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
    if !matches!(session.version, 1 | 2 | SESSION_VERSION) || session.repositories.is_empty() {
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
    RevertLine {
        path: PathBuf,
        change_index: usize,
        expected_line: String,
    },
    DeleteBranch(String),
    AbortMerge,
    Push {
        remote: String,
        branch: String,
        set_upstream: bool,
    },
    ResolveConflict {
        path: PathBuf,
        side: ConflictSide,
    },
    StageWithMarkers(PathBuf),
    StageAllWithConflicts(usize),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DiffLineKind {
    Metadata,
    Hunk,
    Context,
    Addition,
    Deletion,
}

const DIFF_ROW_HEIGHT: f32 = 20.0;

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
    let mut description = html_to_text(description_html)?;
    let criteria = html_to_text(criteria_html)?;
    if !criteria.is_empty() {
        if !description.is_empty() {
            description.push_str("\n\n");
        }
        description.push_str("Acceptance criteria\n");
        description.push_str(&criteria);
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
                "az boards work-item show --id {story_id} --organization \"{organization}\" --detect false --output json --only-show-errors"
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
    let output = String::from_utf8(stdout).map_err(|error| error.to_string())?;
    parse_story_details_json(&output, story_id, organization)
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
    SwitchBranch(String),
    CreateBranch,
    MergeBranch(String),
    DeleteBranch(String),
    AbortMerge,
    SelectFile {
        path: PathBuf,
        index_status: char,
        staged: bool,
    },
    SelectCommit(String),
    SetDiffOptions {
        context_lines: u8,
        ignore_whitespace: bool,
    },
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
    AskRevertLine {
        path: PathBuf,
        change_index: usize,
        expected_line: String,
    },
    Stage(PathBuf),
    Unstage(PathBuf),
    StageAll,
    UnstageAll,
    AskDiscard(PathBuf),
    Commit,
    Fetch,
    Pull,
    AskPush,
    AskResolveConflict {
        path: PathBuf,
        side: ConflictSide,
    },
}

/// Git work that runs on the per-tab operation worker, followed by a status snapshot.
#[derive(Clone, Debug)]
enum GitOperation {
    Refresh,
    SwitchBranch(String),
    CreateBranch(String),
    MergeBranch(String),
    DeleteBranch(String),
    AbortMerge,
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
    RevertLine {
        path: PathBuf,
        change_index: usize,
        expected_line: String,
    },
    Stage(PathBuf),
    Unstage(PathBuf),
    StageAll,
    UnstageAll,
    Discard(PathBuf),
    Commit {
        message: String,
        amend: bool,
    },
    Fetch {
        remote: String,
        prune: bool,
    },
    Pull,
    Push {
        remote: String,
        set_upstream: bool,
    },
    ResolveConflict {
        path: PathBuf,
        side: ConflictSide,
    },
}

#[derive(Debug, Default)]
struct OperationEffects {
    include_history: bool,
    select_file: Option<(PathBuf, bool)>,
    message: Option<String>,
    clear_branch_name: bool,
    clear_commit_message: bool,
}

struct RefreshData {
    snapshot: RepositorySnapshot,
    /// Present only for full refreshes, which also reload history and repository metadata.
    full: Option<FullRefreshData>,
}

struct FullRefreshData {
    ado_organization: Result<Option<String>, String>,
    remotes: Result<Vec<String>, String>,
}

enum OperationOutcome {
    Failed(String),
    Completed {
        effects: OperationEffects,
        refresh: Result<RefreshData, String>,
    },
}

fn perform_git_operation(
    repository: &Repository,
    operation: GitOperation,
) -> io::Result<OperationEffects> {
    let mut effects = OperationEffects::default();
    match operation {
        GitOperation::Refresh => effects.include_history = true,
        GitOperation::SwitchBranch(branch) => {
            repository.switch_branch(&branch)?;
            effects.include_history = true;
        }
        GitOperation::CreateBranch(branch) => {
            repository.create_and_switch_branch(&branch)?;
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
        GitOperation::AbortMerge => {
            repository.abort_merge()?;
            effects.message = Some("Merge aborted.".to_owned());
        }
        GitOperation::ApplyHunk {
            path,
            hunk_index,
            unstage,
        } => {
            repository.apply_diff_hunk(&path, hunk_index, unstage)?;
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
        } => {
            repository.apply_diff_line(&path, change_index, &expected_line, unstage)?;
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
        GitOperation::RevertLine {
            path,
            change_index,
            expected_line,
        } => {
            repository.revert_diff_line(&path, change_index, &expected_line)?;
            effects.message = Some("Line reverted.".to_owned());
            effects.select_file = Some((path, false));
        }
        GitOperation::Stage(path) => repository.stage(path)?,
        GitOperation::Unstage(path) => repository.unstage(path)?,
        GitOperation::StageAll => repository.stage_all()?,
        GitOperation::UnstageAll => repository.unstage_all()?,
        GitOperation::Discard(path) => repository.discard_worktree(path)?,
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
        GitOperation::Fetch { remote, prune } => {
            repository.fetch(&remote, prune)?;
            effects.message = Some(format!("Fetched {remote}."));
        }
        GitOperation::Pull => {
            repository.pull_fast_forward()?;
            effects.message = Some("Pulled (fast-forward).".to_owned());
            effects.include_history = true;
        }
        GitOperation::Push {
            remote,
            set_upstream,
        } => {
            let branch = repository.push_current_branch(&remote, set_upstream)?;
            effects.message = Some(format!("Pushed '{branch}' to {remote}."));
        }
        GitOperation::ResolveConflict { path, side } => {
            repository.resolve_conflict(&path, side)?;
            effects.message = Some(format!(
                "Resolved '{}' using {}.",
                path.display(),
                conflict_side_label(side)
            ));
            effects.select_file = Some((path, true));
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
    let snapshot = repository.snapshot().map_err(|error| error.to_string())?;
    let full = include_history.then(|| FullRefreshData {
        ado_organization: repository
            .ado_organization()
            .map_err(|error| error.to_string()),
        remotes: repository.remotes().map_err(|error| error.to_string()),
    });
    Ok(RefreshData { snapshot, full })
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

fn run_git_operation(root: PathBuf, operation: GitOperation) -> OperationOutcome {
    let repository = match Repository::open(root) {
        Ok(repository) => repository,
        Err(error) => return OperationOutcome::Failed(error.to_string()),
    };
    match perform_git_operation(&repository, operation) {
        Ok(effects) => {
            let refresh = load_refresh_data(&repository, effects.include_history);
            OperationOutcome::Completed { effects, refresh }
        }
        Err(error) => OperationOutcome::Failed(error.to_string()),
    }
}

struct RepoTab {
    repository: Repository,
    head: String,
    branches: Vec<String>,
    branches_receiver: Option<Receiver<Result<Vec<String>, String>>>,
    selected_branch: String,
    commits: Vec<CommitSummary>,
    commits_receiver: Option<Receiver<Result<Vec<CommitSummary>, String>>>,
    worktrees: Vec<WorktreeInfo>,
    worktrees_state: WorktreesState,
    worktrees_receiver: Option<Receiver<Result<Vec<WorktreeInfo>, String>>>,
    worktrees_expanded: bool,
    story_override: Option<String>,
    story_id_input: String,
    story_id: Option<String>,
    ado_organization: Option<String>,
    story_details: StoryDetailsState,
    story_details_receiver: Option<Receiver<Result<StoryDetails, String>>>,
    show_story_details: bool,
    statuses: Vec<FileStatus>,
    merge_in_progress: bool,
    selection: Option<Selection>,
    selected_hunk: usize,
    selected_change: usize,
    scroll_to_selected_change: bool,
    diff: String,
    diff_revision: u64,
    diff_receiver: Option<Receiver<Result<String, String>>>,
    search: DiffSearch,
    diff_context_lines: u8,
    ignore_whitespace: bool,
    commit_message: String,
    amend: bool,
    branch_name: String,
    status_message: String,
    confirmation: Option<Confirmation>,
    operation_receiver: Option<Receiver<OperationOutcome>>,
    remotes: Vec<String>,
    selected_remote: String,
    prune_on_fetch: bool,
    upstream: Option<UpstreamStatus>,
    prefilled_merge_message: Option<String>,
}

struct GitGuiApp {
    tabs: Vec<RepoTab>,
    active_tab: usize,
    group_by_story: bool,
    open_path: String,
    open_error: String,
    session_file: Option<PathBuf>,
}

#[derive(Default)]
struct RepoTabUiResult {
    open_worktree: Option<PathBuf>,
    story_override_changed: bool,
    worktrees_expanded_changed: bool,
}

impl RepoTab {
    fn new(repository: Repository) -> Self {
        let mut tab = Self {
            repository,
            head: String::new(),
            branches: Vec::new(),
            branches_receiver: None,
            selected_branch: String::new(),
            commits: Vec::new(),
            commits_receiver: None,
            worktrees: Vec::new(),
            worktrees_state: WorktreesState::Idle,
            worktrees_receiver: None,
            worktrees_expanded: false,
            story_override: None,
            story_id_input: String::new(),
            story_id: None,
            ado_organization: None,
            story_details: StoryDetailsState::Idle,
            story_details_receiver: None,
            show_story_details: false,
            statuses: Vec::new(),
            merge_in_progress: false,
            selection: None,
            selected_hunk: 0,
            selected_change: 0,
            scroll_to_selected_change: false,
            diff: String::new(),
            diff_revision: 0,
            diff_receiver: None,
            search: DiffSearch::default(),
            diff_context_lines: 3,
            ignore_whitespace: false,
            commit_message: String::new(),
            amend: false,
            branch_name: String::new(),
            status_message: String::new(),
            confirmation: None,
            operation_receiver: None,
            remotes: Vec::new(),
            selected_remote: String::new(),
            prune_on_fetch: false,
            upstream: None,
            prefilled_merge_message: None,
        };
        tab.start_operation(GitOperation::Refresh);
        tab
    }

    fn operation_running(&self) -> bool {
        self.operation_receiver.is_some()
    }

    fn start_operation(&mut self, operation: GitOperation) {
        if self.operation_running() {
            self.status_message = "Another Git operation is still running.".to_owned();
            return;
        }
        let root = self.repository.root().to_path_buf();
        let (sender, receiver) = mpsc::channel();
        self.operation_receiver = Some(receiver);
        thread::spawn(move || {
            let _ = sender.send(run_git_operation(root, operation));
        });
    }

    fn poll_operation(&mut self, context: &egui::Context) {
        match self.operation_receiver.as_ref().map(Receiver::try_recv) {
            Some(Ok(outcome)) => {
                self.operation_receiver = None;
                self.apply_operation_outcome(outcome);
                context.request_repaint();
            }
            Some(Err(TryRecvError::Disconnected)) => {
                self.operation_receiver = None;
                self.status_message = "Git worker stopped before returning a result.".to_owned();
                context.request_repaint();
            }
            Some(Err(TryRecvError::Empty)) => {
                context.request_repaint_after(Duration::from_millis(100));
            }
            None => {}
        }
    }

    fn apply_operation_outcome(&mut self, outcome: OperationOutcome) {
        let (effects, refresh) = match outcome {
            OperationOutcome::Failed(error) => {
                self.status_message = error;
                return;
            }
            OperationOutcome::Completed { effects, refresh } => (effects, refresh),
        };
        if effects.clear_branch_name {
            self.branch_name.clear();
        }
        if effects.clear_commit_message {
            self.commit_message.clear();
            self.amend = false;
        }
        match refresh {
            Ok(data) => {
                self.apply_refresh(data, effects.select_file.is_none());
                if let Some((path, prefer_staged)) = effects.select_file {
                    self.select_refreshed_file(path, prefer_staged);
                }
                if let Some(message) = effects.message {
                    self.status_message = message;
                }
            }
            Err(error) => {
                self.status_message = match effects.message {
                    Some(message) => format!("{message} Refresh failed: {error}"),
                    None => error,
                };
            }
        }
    }

    fn apply_refresh(&mut self, data: RefreshData, keep_selection: bool) {
        let full_refresh = data.full.is_some();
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
            if self.commit_message.trim().is_empty() {
                if let Some(message) = snapshot.merge_message.clone() {
                    self.commit_message = message.clone();
                    self.prefilled_merge_message = Some(message);
                }
            }
            self.amend = false;
        } else if !snapshot.merge_in_progress {
            if let Some(message) = self.prefilled_merge_message.take() {
                if self.commit_message == message {
                    self.commit_message.clear();
                }
            }
        }
        self.head = snapshot.head;
        self.selected_branch = self.head.clone();
        self.statuses = snapshot.statuses;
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
        if let Some(selection) = next_file {
            self.selection = Some(selection);
            self.reload_selected_diff();
        } else if !previous_commit_kept {
            self.selection = None;
            self.selected_hunk = 0;
            self.selected_change = 0;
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
    }

    fn request_branches(&mut self) {
        let root = self.repository.root().to_path_buf();
        let (sender, receiver) = mpsc::channel();
        self.branches.clear();
        self.branches_receiver = Some(receiver);
        thread::spawn(move || {
            let result = Repository::open(root)
                .and_then(|repository| repository.branches())
                .map_err(|error| error.to_string());
            let _ = sender.send(result);
        });
    }

    fn poll_branches(&mut self, context: &egui::Context) {
        match self.branches_receiver.as_ref().map(Receiver::try_recv) {
            Some(Ok(result)) => {
                self.branches_receiver = None;
                match result {
                    Ok(branches) => self.branches = branches,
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
        let root = self.repository.root().to_path_buf();
        let (sender, receiver) = mpsc::channel();
        self.commits.clear();
        self.commits_receiver = Some(receiver);
        thread::spawn(move || {
            let result = Repository::open(root)
                .and_then(|repository| repository.recent_commits(30))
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
        let repository_path = self.repository.root().to_path_buf();
        let (sender, receiver) = mpsc::channel();
        self.worktrees_receiver = Some(receiver);
        self.worktrees_state = WorktreesState::Loading;
        thread::spawn(move || {
            let result = Repository::open(repository_path)
                .and_then(|repository| repository.worktrees())
                .map_err(|error| error.to_string());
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

    fn execute(&mut self, action: Action) {
        match action {
            Action::Refresh => self.start_operation(GitOperation::Refresh),
            Action::SwitchBranch(branch) => {
                self.start_operation(GitOperation::SwitchBranch(branch));
            }
            Action::CreateBranch => {
                self.start_operation(GitOperation::CreateBranch(self.branch_name.clone()));
            }
            Action::MergeBranch(branch) => {
                self.start_operation(GitOperation::MergeBranch(branch));
            }
            Action::DeleteBranch(branch) => {
                self.confirmation = Some(Confirmation::DeleteBranch(branch));
            }
            Action::AbortMerge => self.confirmation = Some(Confirmation::AbortMerge),
            Action::SelectFile {
                path,
                index_status,
                staged,
            } => {
                self.selection = Some(Selection::File {
                    path: path.clone(),
                    staged,
                    index_status,
                });
                self.selected_hunk = 0;
                self.selected_change = 0;
                self.request_selected_diff();
            }
            Action::SelectCommit(hash) => {
                self.selection = Some(Selection::Commit(hash.clone()));
                self.selected_hunk = 0;
                self.selected_change = 0;
                self.request_selected_diff();
            }
            Action::SetDiffOptions {
                context_lines,
                ignore_whitespace,
            } => {
                self.diff_context_lines = context_lines;
                self.ignore_whitespace = ignore_whitespace;
                self.reload_selected_diff();
            }
            Action::ApplyHunk {
                path,
                hunk_index,
                unstage,
            } => self.start_operation(GitOperation::ApplyHunk {
                path,
                hunk_index,
                unstage,
            }),
            Action::ApplyLine {
                path,
                change_index,
                expected_line,
                unstage,
            } => self.start_operation(GitOperation::ApplyLine {
                path,
                change_index,
                expected_line,
                unstage,
            }),
            Action::AskRevertLine {
                path,
                change_index,
                expected_line,
            } => {
                self.confirmation = Some(Confirmation::RevertLine {
                    path,
                    change_index,
                    expected_line,
                });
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
            Action::Unstage(path) => self.start_operation(GitOperation::Unstage(path)),
            Action::StageAll => {
                let conflicts = self
                    .statuses
                    .iter()
                    .filter(|status| status.is_unmerged())
                    .count();
                if conflicts > 0 {
                    self.confirmation = Some(Confirmation::StageAllWithConflicts(conflicts));
                } else {
                    self.start_operation(GitOperation::StageAll);
                }
            }
            Action::UnstageAll => self.start_operation(GitOperation::UnstageAll),
            Action::AskDiscard(path) => {
                self.confirmation = Some(Confirmation::Discard(path));
            }
            Action::Commit => self.start_operation(GitOperation::Commit {
                message: self.commit_message.clone(),
                amend: self.amend,
            }),
            Action::Fetch => self.start_operation(GitOperation::Fetch {
                remote: self.selected_remote.clone(),
                prune: self.prune_on_fetch,
            }),
            Action::Pull => self.start_operation(GitOperation::Pull),
            Action::AskPush => {
                self.confirmation = Some(Confirmation::Push {
                    remote: self.selected_remote.clone(),
                    branch: self.head.clone(),
                    set_upstream: self.upstream.is_none(),
                });
            }
            Action::AskResolveConflict { path, side } => {
                self.confirmation = Some(Confirmation::ResolveConflict { path, side });
            }
        }
    }

    fn selected_file(&self) -> Option<(&PathBuf, bool)> {
        match self.selection.as_ref()? {
            Selection::File { path, staged, .. } => Some((path, *staged)),
            Selection::Commit(_) => None,
        }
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
        self.diff_revision = self.diff_revision.wrapping_add(1);
    }

    fn current_diff_options(&self) -> DiffOptions {
        DiffOptions {
            context_lines: self.diff_context_lines,
            ignore_whitespace: self.ignore_whitespace,
        }
    }

    fn reload_selected_diff(&mut self) {
        self.selected_hunk = 0;
        self.selected_change = 0;
        self.request_selected_diff();
    }

    fn request_selected_diff(&mut self) {
        let Some(selection) = self.selection.clone() else {
            return;
        };
        let root = self.repository.root().to_path_buf();
        let options = self.current_diff_options();
        let (sender, receiver) = mpsc::channel();
        self.set_diff("Loading diff...".to_owned());
        self.diff_receiver = Some(receiver);
        thread::spawn(move || {
            let result = Repository::open(root).and_then(|repository| match selection {
                Selection::File {
                    path,
                    staged,
                    index_status,
                } => {
                    if index_status == '?' && !staged {
                        repository.untracked_diff_with_options(&path, options)
                    } else {
                        repository.diff_with_options(&path, staged, options)
                    }
                }
                Selection::Commit(hash) => repository.commit_diff(&hash),
            });
            let _ = sender.send(result.map_err(|error| error.to_string()));
        });
    }

    fn poll_selected_diff(&mut self, context: &egui::Context) {
        match self.diff_receiver.as_ref().map(Receiver::try_recv) {
            Some(Ok(result)) => {
                self.set_diff(result.unwrap_or_else(|error| error));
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
                        ui.hyperlink_to("Open work item", &details.url);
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

    fn ui(&mut self, ui: &mut egui::Ui) -> RepoTabUiResult {
        self.poll_operation(ui.ctx());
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
        let mut worktrees_expanded_changed = false;
        let mut request_worktrees = false;
        let mut request_story_details = false;
        let mut story_override_change = None;
        let mut story_assignment_error = None;
        egui::Panel::top("repository-toolbar")
            .resizable(false)
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.strong(self.repository.root().display().to_string());
                    if let (Some(story_id), Some(organization)) =
                        (&self.story_id, &self.ado_organization)
                    {
                        ui.hyperlink_to(
                            format!("Story {story_id}"),
                            format!("{organization}/_workitems/edit/{story_id}"),
                        );
                        if ui.button("Details").clicked() {
                            request_story_details = true;
                        }
                    }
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
                    ui.separator();
                    ui.add_enabled_ui(self.branches_receiver.is_none(), |ui| {
                        egui::ComboBox::from_id_salt("branch-selector")
                            .selected_text(&self.selected_branch)
                            .width(190.0)
                            .show_ui(ui, |ui| {
                                for branch in &self.branches {
                                    if ui
                                        .selectable_label(self.selected_branch == *branch, branch)
                                        .clicked()
                                    {
                                        self.selected_branch = branch.clone();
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
                        && self.branches.contains(&self.selected_branch)
                        && !self.merge_in_progress;
                    if ui
                        .add_enabled(is_other_branch, egui::Button::new("Switch"))
                        .clicked()
                    {
                        actions.push(Action::SwitchBranch(self.selected_branch.clone()));
                    }
                    ui.add_enabled_ui(!busy, |ui| {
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
                    }
                    if ui
                        .add_enabled(is_other_branch, egui::Button::new("Merge"))
                        .clicked()
                    {
                        actions.push(Action::MergeBranch(self.selected_branch.clone()));
                    }
                    if ui
                        .add_enabled(is_other_branch, egui::Button::new("Delete"))
                        .clicked()
                    {
                        actions.push(Action::DeleteBranch(self.selected_branch.clone()));
                    }
                    if ui
                        .add_enabled(
                            !busy && self.merge_in_progress,
                            egui::Button::new("Abort Merge"),
                        )
                        .clicked()
                    {
                        actions.push(Action::AbortMerge);
                    }
                    if ui
                        .add_enabled(!busy, egui::Button::new("Refresh"))
                        .clicked()
                    {
                        actions.push(Action::Refresh);
                    }
                    if busy {
                        ui.spinner();
                        ui.label("Running Git...");
                    }
                });
                ui.horizontal_wrapped(|ui| {
                    if self.remotes.is_empty() {
                        ui.label("No remotes configured.");
                        return;
                    }
                    ui.label("Remote");
                    ui.add_enabled_ui(!busy, |ui| {
                        egui::ComboBox::from_id_salt("remote-selector")
                            .selected_text(&self.selected_remote)
                            .width(140.0)
                            .show_ui(ui, |ui| {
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
                    let remote_selected = !busy && self.remotes.contains(&self.selected_remote);
                    if ui
                        .add_enabled(remote_selected, egui::Button::new("Fetch"))
                        .clicked()
                    {
                        actions.push(Action::Fetch);
                    }
                    let can_pull = !busy
                        && !self.merge_in_progress
                        && self
                            .upstream
                            .as_ref()
                            .is_some_and(|upstream| !upstream.gone);
                    if ui
                        .add_enabled(can_pull, egui::Button::new("Pull (fast-forward)"))
                        .clicked()
                    {
                        actions.push(Action::Pull);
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
                    }
                    ui.label(upstream_summary(self.upstream.as_ref()));
                });
            });

        egui::Panel::bottom("commit-panel")
            .resizable(false)
            .show(ui, |ui| {
                ui.add_enabled_ui(!busy, |ui| {
                    ui.horizontal(|ui| {
                        ui.add_sized(
                            [ui.available_width() - 230.0, 72.0],
                            egui::TextEdit::multiline(&mut self.commit_message)
                                .desired_rows(3)
                                .hint_text("Commit message"),
                        );
                        ui.vertical(|ui| {
                            ui.add_enabled_ui(!self.merge_in_progress, |ui| {
                                ui.checkbox(&mut self.amend, "Amend");
                            });
                            let unresolved = self.statuses.iter().any(FileStatus::is_unmerged);
                            let can_commit = !unresolved
                                && (self.statuses.iter().any(FileStatus::is_staged)
                                    || self.merge_in_progress
                                    || (self.amend && !self.commits.is_empty()));
                            if ui
                                .add_enabled(can_commit, egui::Button::new("Commit"))
                                .clicked()
                            {
                                actions.push(Action::Commit);
                            }
                            if unresolved {
                                ui.label("Resolve conflicts first");
                            }
                        });
                    });
                });
                ui.separator();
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
                            .filter(|status| status.is_unstaged())
                            .count()
                    ));
                    if !self.status_message.is_empty() {
                        ui.separator();
                        ui.label(&self.status_message);
                    }
                });
            });

        egui::Panel::left("changes-panel")
            .resizable(true)
            .default_size(360.0)
            .min_size(280.0)
            .show(ui, |ui| {
                ui.heading(format!(
                    "Staged Changes ({})",
                    self.statuses.iter().filter(|status| status.is_staged()).count()
                ));
                egui::ScrollArea::vertical()
                    .id_salt("staged-files")
                    .max_height(240.0)
                    .show(ui, |ui| {
                        for status in self.statuses.iter().filter(|status| status.is_staged()) {
                            let selected = matches!(
                                &self.selection,
                                Some(Selection::File { path, staged: true, .. }) if path == &status.path
                            );
                            let label = format!("{}  {}", status.index_status, status.path.display());
                            if ui.selectable_label(selected, label).clicked() {
                                actions.push(Action::SelectFile {
                                    path: status.path.clone(),
                                    index_status: status.index_status,
                                    staged: true,
                                });
                            }
                        }
                    });
                ui.separator();
                ui.heading(format!(
                    "Unstaged Changes ({})",
                    self.statuses.iter().filter(|status| status.is_unstaged()).count()
                ));
                egui::ScrollArea::vertical()
                    .id_salt("unstaged-files")
                    .show(ui, |ui| {
                        for status in self.statuses.iter().filter(|status| status.is_unstaged()) {
                            let selected = matches!(
                                &self.selection,
                                Some(Selection::File { path, staged: false, .. }) if path == &status.path
                            );
                            let (code, color) = if status.is_unmerged() {
                                ('U', Some(egui::Color32::from_rgb(235, 110, 90)))
                            } else if status.index_status == '?' {
                                ('?', None)
                            } else {
                                (status.worktree_status, None)
                            };
                            let mut label =
                                egui::RichText::new(format!("{code}  {}", status.path.display()));
                            if let Some(color) = color {
                                label = label.color(color);
                            }
                            if ui.selectable_label(selected, label).clicked() {
                                actions.push(Action::SelectFile {
                                    path: status.path.clone(),
                                    index_status: status.index_status,
                                    staged: false,
                                });
                            }
                        }
                    });
                ui.separator();
                let selection = self.selected_file();
                ui.add_enabled_ui(!busy, |ui| ui.horizontal_wrapped(|ui| {
                    if ui
                        .add_enabled(
                            selection.is_some_and(|(_, staged)| !staged),
                            egui::Button::new("Stage"),
                        )
                        .clicked()
                    {
                        if let Some((path, _)) = selection {
                            actions.push(Action::Stage(path.clone()));
                        }
                    }
                    if ui
                        .add_enabled(
                            selection.is_some_and(|(_, staged)| staged),
                            egui::Button::new("Unstage"),
                        )
                        .clicked()
                    {
                        if let Some((path, _)) = selection {
                            actions.push(Action::Unstage(path.clone()));
                        }
                    }
                    if ui.button("Stage All").clicked() {
                        actions.push(Action::StageAll);
                    }
                    if ui.button("Unstage All").clicked() {
                        actions.push(Action::UnstageAll);
                    }
                    if ui
                        .add_enabled(
                            selection.is_some_and(|(_, staged)| !staged),
                            egui::Button::new("Discard"),
                        )
                        .clicked()
                    {
                        if let Some((path, _)) = selection {
                            actions.push(Action::AskDiscard(path.clone()));
                        }
                    }
                }));
            });

        egui::CentralPanel::default().show(ui, |ui| {
            let worktree_count = if matches!(&self.worktrees_state, WorktreesState::Loaded) {
                format!(" ({})", self.worktrees.len())
            } else {
                String::new()
            };
            let worktree_label = if self.worktrees_expanded {
                format!("Hide Worktrees{worktree_count}")
            } else {
                format!("Show Worktrees{worktree_count}")
            };
            if ui.button(worktree_label).clicked() {
                self.worktrees_expanded = !self.worktrees_expanded;
                worktrees_expanded_changed = true;
            }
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
                                let branch =
                                    worktree.branch.as_deref().unwrap_or(if worktree.detached {
                                        "detached HEAD"
                                    } else {
                                        "bare"
                                    });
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
                .max_height(190.0)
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
            ui.separator();
            let selected_file = match self.selection.as_ref() {
                Some(Selection::File {
                    path,
                    staged,
                    index_status,
                }) => Some((path.clone(), *staged, *index_status)),
                _ => None,
            };
            let mut context_lines = self.diff_context_lines;
            let mut ignore_whitespace = self.ignore_whitespace;
            let mut diff_options_changed = false;
            ui.horizontal(|ui| {
                ui.add_enabled_ui(selected_file.is_some(), |ui| {
                    egui::ComboBox::from_id_salt("diff-context-lines")
                        .selected_text(format!("Context: {}", context_lines))
                        .show_ui(ui, |ui| {
                            for value in [0u8, 1, 3, 5, 10] {
                                if ui
                                    .selectable_value(&mut context_lines, value, value.to_string())
                                    .changed()
                                {
                                    diff_options_changed = true;
                                }
                            }
                        });
                    if ui
                        .checkbox(&mut ignore_whitespace, "Ignore whitespace")
                        .changed()
                    {
                        diff_options_changed = true;
                    }
                });
            });
            if diff_options_changed {
                actions.push(Action::SetDiffOptions {
                    context_lines,
                    ignore_whitespace,
                });
            }
            let all_rows = diff_display_lines(&self.diff);
            let changed_lines = diff_change_lines(&all_rows);
            let hunk_count = diff_hunk_count(&self.diff);
            let change_count = changed_lines.len();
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
                    ui.colored_label(egui::Color32::from_rgb(235, 110, 90), "Merge conflict:");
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
                    });
                    ui.label("Or edit the file, then Mark Resolved.");
                });
            }
            let partial_actions_enabled = selected_conflict.is_none()
                && partial_diff_actions_enabled(self.diff_context_lines, self.ignore_whitespace);
            ui.horizontal(|ui| {
                if let Some((path, staged, index_status)) = selected_file.as_ref() {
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
                        if let Some(change) = first_change_in_hunk(&all_rows, self.selected_hunk) {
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
                        if let Some(change) = first_change_in_hunk(&all_rows, self.selected_hunk) {
                            self.selected_change = change;
                        }
                        self.scroll_to_selected_change = true;
                    }
                    if ui
                        .add_enabled(
                            !busy
                                && hunk_count > 0
                                && *index_status != '?'
                                && partial_actions_enabled,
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
                    if *index_status == '?' {
                        ui.label("Untracked files can only be staged whole.");
                    } else if selected_conflict.is_some() {
                        ui.label("Resolve the conflict before staging hunks or lines.");
                    } else if !partial_actions_enabled {
                        ui.label("Reset diff options to stage or revert hunks and lines.");
                    }
                } else {
                    ui.label("Commit diff");
                }
            });
            ui.horizontal(|ui| {
                if let Some((path, staged, index_status)) = selected_file.as_ref() {
                    if let Some(line) = changed_lines.get(self.selected_change) {
                        let change_hunk = hunk_for_change(&all_rows, self.selected_change);
                        ui.monospace(format!(
                            "Change {} of {} (hunk {} of {}): {}",
                            self.selected_change + 1,
                            change_count,
                            change_hunk + 1,
                            hunk_count,
                            line.trim_end()
                        ));
                    } else {
                        ui.label("No changed lines");
                    }
                    if ui
                        .add_enabled(self.selected_change > 0, egui::Button::new("Previous Line"))
                        .clicked()
                    {
                        self.selected_change -= 1;
                        self.selected_hunk = hunk_for_change(&all_rows, self.selected_change);
                        self.scroll_to_selected_change = true;
                    }
                    if ui
                        .add_enabled(
                            self.selected_change + 1 < change_count,
                            egui::Button::new("Next Line"),
                        )
                        .clicked()
                    {
                        self.selected_change += 1;
                        self.selected_hunk = hunk_for_change(&all_rows, self.selected_change);
                        self.scroll_to_selected_change = true;
                    }
                    if ui
                        .add_enabled(
                            !busy
                                && change_count > 0
                                && *index_status != '?'
                                && partial_actions_enabled,
                            egui::Button::new(if *staged {
                                "Unstage Line"
                            } else {
                                "Stage Line"
                            }),
                        )
                        .clicked()
                    {
                        if let Some(line) = changed_lines.get(self.selected_change) {
                            actions.push(Action::ApplyLine {
                                path: path.clone(),
                                change_index: self.selected_change,
                                expected_line: (*line).to_owned(),
                                unstage: *staged,
                            });
                        }
                    }
                    if ui
                        .add_enabled(
                            !busy
                                && change_count > 0
                                && !*staged
                                && *index_status != '?'
                                && partial_actions_enabled,
                            egui::Button::new("Revert Line"),
                        )
                        .clicked()
                    {
                        if let Some(line) = changed_lines.get(self.selected_change) {
                            actions.push(Action::AskRevertLine {
                                path: path.clone(),
                                change_index: self.selected_change,
                                expected_line: (*line).to_owned(),
                            });
                        }
                    }
                }
            });
            let hunk_rows;
            let diff_rows: &[DiffDisplayLine<'_>] = if selected_file.is_some() && hunk_count > 0 {
                hunk_rows = selected_hunk_rows(&all_rows, self.selected_hunk);
                &hunk_rows
            } else {
                &all_rows
            };
            let focus_search =
                ui.input(|input| input.modifiers.ctrl && input.key_pressed(egui::Key::F));
            let next_search = ui.input(|input| input.key_pressed(egui::Key::F7));
            let previous_search =
                ui.input(|input| input.modifiers.shift && input.key_pressed(egui::Key::F7));
            ui.horizontal(|ui| {
                ui.label("Find");
                let response = ui.add(
                    egui::TextEdit::singleline(&mut self.search.query)
                        .desired_width(240.0)
                        .hint_text("Search diff"),
                );
                if focus_search {
                    response.request_focus();
                }
            });
            self.search
                .update(diff_rows, self.diff_revision, self.selected_hunk);
            if previous_search {
                self.search.previous();
            } else if next_search {
                self.search.next();
            }
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(
                        !self.search.match_rows.is_empty(),
                        egui::Button::new("Previous Match"),
                    )
                    .clicked()
                {
                    self.search.previous();
                }
                if ui
                    .add_enabled(
                        !self.search.match_rows.is_empty(),
                        egui::Button::new("Next Match"),
                    )
                    .clicked()
                {
                    self.search.next();
                }
                if self.search.query.is_empty() {
                    ui.label("Case-insensitive");
                } else if self.search.match_rows.is_empty() {
                    ui.label("No matches");
                } else {
                    ui.label(format!(
                        "{} of {}",
                        self.search.selected_match + 1,
                        self.search.match_rows.len()
                    ));
                }
            });
            ui.separator();
            let row_pitch = DIFF_ROW_HEIGHT + ui.spacing().item_spacing.y;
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
            if let Some(row) = scroll_row {
                diff_scroll = diff_scroll.vertical_scroll_offset(diff_scroll_offset(
                    row,
                    row_pitch,
                    ui.available_height(),
                ));
            }
            let map_markers = diff_map_markers(&all_rows);
            ui.horizontal_top(|ui| {
                if !map_markers.is_empty() {
                    ui.vertical(|ui| {
                        ui.label(egui::RichText::new("Map").small());
                        let map_height = ui.available_height().clamp(120.0, 320.0);
                        if let Some(marker) = draw_diff_change_map(
                            ui,
                            &map_markers,
                            hunk_for_change(&all_rows, self.selected_change),
                            self.selected_change,
                            map_height,
                        ) {
                            self.selected_hunk = marker.hunk_index;
                            self.selected_change = marker.change_index;
                            self.search.scroll_pending = false;
                            self.scroll_to_selected_change = true;
                        }
                    });
                }
                diff_scroll.show_rows(ui, DIFF_ROW_HEIGHT, diff_rows.len(), |ui, visible_rows| {
                    // The scroll area inherits the surrounding horizontal layout; rows must stack.
                    ui.vertical(|ui| {
                        for row_index in visible_rows {
                            let row = &diff_rows[row_index];
                            let (foreground, background) = match row.kind {
                                DiffLineKind::Metadata => (
                                    egui::Color32::from_rgb(145, 153, 162),
                                    egui::Color32::TRANSPARENT,
                                ),
                                DiffLineKind::Hunk => (
                                    egui::Color32::from_rgb(125, 185, 245),
                                    egui::Color32::from_rgb(38, 50, 68),
                                ),
                                DiffLineKind::Context => (
                                    egui::Color32::from_rgb(210, 214, 218),
                                    egui::Color32::TRANSPARENT,
                                ),
                                DiffLineKind::Addition => (
                                    egui::Color32::from_rgb(112, 214, 151),
                                    egui::Color32::from_rgb(31, 57, 41),
                                ),
                                DiffLineKind::Deletion => (
                                    egui::Color32::from_rgb(244, 137, 137),
                                    egui::Color32::from_rgb(65, 38, 41),
                                ),
                            };
                            let background = if self.search.active_row() == Some(row_index) {
                                egui::Color32::from_rgb(112, 90, 37)
                            } else if self.search.match_rows.binary_search(&row_index).is_ok() {
                                egui::Color32::from_rgb(70, 67, 41)
                            } else if row.change_index == Some(self.selected_change) {
                                egui::Color32::from_rgb(82, 75, 38)
                            } else {
                                background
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
                                let number_color = egui::Color32::from_rgb(132, 141, 150);
                                ui.add_sized(
                                    [48.0, DIFF_ROW_HEIGHT],
                                    egui::Label::new(
                                        egui::RichText::new(old_line)
                                            .monospace()
                                            .color(number_color),
                                    ),
                                );
                                ui.add_sized(
                                    [48.0, DIFF_ROW_HEIGHT],
                                    egui::Label::new(
                                        egui::RichText::new(new_line)
                                            .monospace()
                                            .color(number_color),
                                    ),
                                );
                                ui.label(
                                    egui::RichText::new(row.text)
                                        .monospace()
                                        .color(foreground)
                                        .background_color(background),
                                );
                            });
                        }
                    });
                });
            });
        });

        for action in actions {
            self.execute(action);
        }
        self.poll_operation(ui.ctx());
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
        self.show_confirmation(ui.ctx());
        RepoTabUiResult {
            open_worktree,
            story_override_changed,
            worktrees_expanded_changed,
        }
    }

    fn show_confirmation(&mut self, context: &egui::Context) {
        let Some(confirmation) = self.confirmation.clone() else {
            return;
        };
        let prompt = match &confirmation {
            Confirmation::Discard(path) => format!(
                "Discard unstaged changes to '{}'? This cannot be undone.",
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
            Confirmation::DeleteBranch(branch) => format!(
                "Delete local branch '{branch}'? Git will refuse if it has unmerged commits."
            ),
            Confirmation::AbortMerge => format!(
                "Abort the merge on '{}'? This discards conflict-resolution work.",
                self.head
            ),
            Confirmation::Push {
                remote,
                branch,
                set_upstream,
            } => format!(
                "Push '{branch}' to '{remote}'?{}",
                if *set_upstream {
                    format!(" '{remote}/{branch}' will become its upstream branch.")
                } else {
                    String::new()
                }
            ),
            Confirmation::ResolveConflict { path, side } => format!(
                "Replace '{}' with {}? Edits made to the conflicted file are lost.",
                path.display(),
                conflict_side_label(*side)
            ),
            Confirmation::StageWithMarkers(path) => format!(
                "'{}' still contains conflict markers. Stage it and mark the conflict resolved anyway?",
                path.display()
            ),
            Confirmation::StageAllWithConflicts(count) => format!(
                "Stage all changes? {count} conflicted file(s) will be marked resolved as they are now."
            ),
        };
        let mut response = None;
        let busy = self.operation_running();
        egui::Window::new("Confirm action")
            .collapsible(false)
            .resizable(false)
            .show(context, |ui| {
                ui.label(prompt);
                ui.horizontal(|ui| {
                    if ui.button("Cancel").clicked() {
                        response = Some(false);
                    }
                    if ui
                        .add_enabled(!busy, egui::Button::new("Confirm"))
                        .clicked()
                    {
                        response = Some(true);
                    }
                });
            });
        if let Some(confirmed) = response {
            self.confirmation = None;
            if confirmed {
                self.confirm(confirmation);
            }
        }
    }

    fn confirm(&mut self, confirmation: Confirmation) {
        let operation = match confirmation {
            Confirmation::Discard(path) => GitOperation::Discard(path),
            Confirmation::RevertLine {
                path,
                change_index,
                expected_line,
            } => GitOperation::RevertLine {
                path,
                change_index,
                expected_line,
            },
            Confirmation::DeleteBranch(branch) => GitOperation::DeleteBranch(branch),
            Confirmation::AbortMerge => GitOperation::AbortMerge,
            Confirmation::Push {
                remote,
                set_upstream,
                ..
            } => GitOperation::Push {
                remote,
                set_upstream,
            },
            Confirmation::ResolveConflict { path, side } => {
                GitOperation::ResolveConflict { path, side }
            }
            Confirmation::StageWithMarkers(path) => GitOperation::Stage(path),
            Confirmation::StageAllWithConflicts(_) => GitOperation::StageAll,
        };
        self.start_operation(operation);
    }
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
            group_by_story: false,
            open_path: String::new(),
            open_error: String::new(),
            session_file,
        }
    }

    fn from_startup_paths(
        command_line_paths: Vec<PathBuf>,
        fallback_path: PathBuf,
        session_file: Option<PathBuf>,
    ) -> io::Result<Self> {
        let mut app = Self::empty(session_file);
        let explicit_paths = !command_line_paths.is_empty();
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
            app.group_by_story = session.group_by_story;
        }
        let active_repository = saved_session
            .as_ref()
            .map(|session| session.active_repository.clone());
        let paths = if explicit_paths {
            command_line_paths
        } else if let Some(session) = saved_session.as_ref() {
            session.repositories.iter().map(PathBuf::from).collect()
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
        if app.tabs.is_empty() && saved_session.is_some() {
            app.add_repository_path(&fallback_path)?;
        }
        if app.tabs.is_empty() {
            return Err(io::Error::other(first_error.unwrap_or_else(|| {
                "no valid Git repositories were provided".to_owned()
            })));
        }
        if let Some(session) = saved_session.as_ref() {
            for assignment in &session.story_overrides {
                if !is_valid_story_id(&assignment.story_id) {
                    continue;
                }
                if let Some(tab) = app
                    .tabs
                    .iter_mut()
                    .find(|tab| tab.repository.root().to_string_lossy() == assignment.repository)
                {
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
        let mut selected_tab = None;
        let mut close_active_tab = false;
        let mut open_repository = false;
        let mut group_by_story = self.group_by_story;
        let mut grouping_changed = false;
        egui::Panel::top("repository-tabs")
            .resizable(false)
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    if ui.checkbox(&mut group_by_story, "Group by story").changed() {
                        grouping_changed = true;
                    }
                    if group_by_story {
                        let story_ids: Vec<Option<String>> =
                            self.tabs.iter().map(|tab| tab.story_id.clone()).collect();
                        for (story_id, indices) in group_story_tabs(&story_ids) {
                            if let Some(story_id) = story_id {
                                egui::CollapsingHeader::new(format!(
                                    "Story {story_id} ({})",
                                    indices.len()
                                ))
                                .id_salt(("story-tab-group", &story_id))
                                .default_open(true)
                                .show(ui, |ui| {
                                    ui.horizontal_wrapped(|ui| {
                                        for index in indices {
                                            let tab = &self.tabs[index];
                                            let label = format!(
                                                "{}  [{}]",
                                                tab.repository.root().display(),
                                                tab.head
                                            );
                                            if ui
                                                .selectable_label(index == self.active_tab, label)
                                                .clicked()
                                            {
                                                selected_tab = Some(index);
                                            }
                                        }
                                    });
                                });
                            } else if let Some(index) = indices.first().copied() {
                                let tab = &self.tabs[index];
                                let label =
                                    format!("{}  [{}]", tab.repository.root().display(), tab.head);
                                if ui
                                    .selectable_label(index == self.active_tab, label)
                                    .clicked()
                                {
                                    selected_tab = Some(index);
                                }
                            }
                        }
                    } else {
                        for (index, tab) in self.tabs.iter().enumerate() {
                            let label =
                                format!("{}  [{}]", tab.repository.root().display(), tab.head);
                            if ui
                                .selectable_label(index == self.active_tab, label)
                                .clicked()
                            {
                                selected_tab = Some(index);
                            }
                        }
                    }
                    if ui
                        .add_enabled(self.tabs.len() > 1, egui::Button::new("Close Tab"))
                        .clicked()
                    {
                        close_active_tab = true;
                    }
                });
                ui.horizontal(|ui| {
                    ui.add_sized(
                        [360.0, 26.0],
                        egui::TextEdit::singleline(&mut self.open_path)
                            .hint_text("Repository path"),
                    );
                    if ui.button("Open Repository").clicked()
                        || ui.input(|input| input.key_pressed(egui::Key::Enter))
                    {
                        open_repository = true;
                    }
                    if !self.open_error.is_empty() {
                        ui.label(&self.open_error);
                    }
                });
            });

        if let Some(index) = selected_tab {
            if self.active_tab != index {
                self.active_tab = index;
                self.persist_session();
            }
        }
        if grouping_changed {
            self.group_by_story = group_by_story;
            self.persist_session();
        }
        if close_active_tab {
            self.close_active_tab();
        }
        if open_repository {
            self.open_repository_tab();
        }
        let tab_result = self.tabs[self.active_tab].ui(ui);
        if tab_result.story_override_changed {
            self.persist_session();
        }
        if tab_result.worktrees_expanded_changed {
            self.persist_session();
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

    fn add_repository_path(&mut self, path: &Path) -> io::Result<usize> {
        let repository = Repository::open(path)?;
        if let Some(index) = self
            .tabs
            .iter()
            .position(|tab| tab.repository.root() == repository.root())
        {
            return Ok(index);
        } else {
            self.tabs.push(RepoTab::new(repository));
            Ok(self.tabs.len() - 1)
        }
    }

    fn close_active_tab(&mut self) {
        if self.tabs.len() > 1 {
            self.tabs.remove(self.active_tab);
            self.active_tab = self.active_tab.min(self.tabs.len() - 1);
            self.persist_session();
        }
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
            group_by_story: self.group_by_story,
            expanded_worktrees: self
                .tabs
                .iter()
                .filter(|tab| tab.worktrees_expanded)
                .map(|tab| tab.repository.root().to_string_lossy().into_owned())
                .collect(),
        };
        if let Err(error) = write_session_file(session_file, &session) {
            self.open_error = format!("Could not save session: {error}");
        }
    }
}

impl eframe::App for GitGuiApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        GitGuiApp::ui(self, ui);
    }
}

fn main() {
    let paths = std::env::args_os().skip(1).map(PathBuf::from).collect();
    let fallback_path = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let app = match GitGuiApp::from_startup_paths(paths, fallback_path, default_session_file()) {
        Ok(app) => app,
        Err(error) => {
            show_startup_error(&error.to_string());
            std::process::exit(1);
        }
    };

    let mut visuals = egui::Visuals::dark();
    visuals.window_fill = egui::Color32::from_rgb(27, 31, 35);
    visuals.panel_fill = egui::Color32::from_rgb(32, 36, 40);
    let native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([1440.0, 900.0]),
        ..Default::default()
    };
    let result = eframe::run_native(
        "Git GUI Rust - egui",
        native_options,
        Box::new(move |creation| {
            creation.egui_ctx.set_visuals(visuals);
            Ok(Box::new(app))
        }),
    );
    if let Err(error) = result {
        show_startup_error(&error.to_string());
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

fn partial_diff_actions_enabled(context_lines: u8, ignore_whitespace: bool) -> bool {
    context_lines == 3 && !ignore_whitespace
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
    let (rect, response) = ui.allocate_exact_size(egui::vec2(16.0, height), egui::Sense::click());
    let response = response.on_hover_text("Click a mark to jump to that changed line");
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 2.0, egui::Color32::from_rgb(22, 26, 29));
    let max_line = markers.iter().map(|marker| marker.line).max().unwrap_or(1);
    let line_span = max_line.saturating_sub(1).max(1) as f32;
    for marker in markers {
        let y =
            rect.top() + (marker.line.saturating_sub(1) as f32 / line_span) * (rect.height() - 3.0);
        let color = if marker.change_index == selected_change {
            egui::Color32::from_rgb(255, 207, 87)
        } else if marker.hunk_index == selected_hunk {
            egui::Color32::from_rgb(180, 190, 200)
        } else {
            match marker.kind {
                DiffLineKind::Addition => egui::Color32::from_rgb(112, 214, 151),
                DiffLineKind::Deletion => egui::Color32::from_rgb(244, 137, 137),
                _ => continue,
            }
        };
        let mark = egui::Rect::from_min_size(
            egui::pos2(rect.left() + 2.0, y),
            egui::vec2(rect.width() - 4.0, 3.0),
        );
        painter.rect_filled(mark, 1.0, color);
    }
    if response.clicked() {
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
        DiffLineKind, DiffSearch, diff_change_lines, diff_display_lines, diff_map_markers,
        diff_scroll_offset, first_change_in_hunk, group_story_tabs, hunk_for_change,
        nearest_diff_map_marker, partial_diff_actions_enabled, selected_hunk_rows,
        story_id_from_branch,
    };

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
    fn partial_actions_require_default_diff_options() {
        assert!(partial_diff_actions_enabled(3, false));
        assert!(!partial_diff_actions_enabled(0, false));
        assert!(!partial_diff_actions_enabled(10, false));
        assert!(!partial_diff_actions_enabled(3, true));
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
    use super::parse_story_details_json;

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
}

#[cfg(test)]
mod repo_tab_tests {
    use super::{
        Action, GitGuiApp, RepoTab, SavedSession, StoryAssignment, read_session_file,
        write_session_file,
    };
    use git_gui_rust_core::Repository;
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use std::sync::mpsc;
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    #[test]
    fn branch_worker_loads_branches_and_discards_superseded_requests() {
        let temp = TempRepository::new();
        temp.git(["config", "user.name", "Rust Git GUI Test"]);
        temp.git(["config", "user.email", "rust-git-gui@example.invalid"]);
        fs::write(temp.path.join("tracked.txt"), "contents\n").unwrap();
        temp.git(["add", "tracked.txt"]);
        temp.git(["commit", "-qm", "initial"]);
        temp.git(["branch", "feature/test"]);
        let mut tab = RepoTab::new(Repository::open(&temp.path).unwrap());
        let (old_sender, old_receiver) = mpsc::channel();
        tab.branches_receiver = Some(old_receiver);
        tab.request_branches();
        assert!(old_sender.send(Ok(vec!["stale".to_owned()])).is_err());
        assert!(tab.branches.is_empty());
        let branches = tab
            .branches_receiver
            .as_ref()
            .unwrap()
            .recv_timeout(Duration::from_secs(10))
            .unwrap()
            .unwrap();
        assert!(branches.iter().any(|branch| branch == "feature/test"));
        let (sender, receiver) = mpsc::channel();
        tab.branches_receiver = Some(receiver);
        sender.send(Ok(branches)).unwrap();
        tab.poll_branches(&eframe::egui::Context::default());
        assert!(tab.branches.iter().any(|branch| branch == "feature/test"));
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
        assert!(file_diff.contains("+changed"));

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
        assert!(commit_diff.contains("+original"));
    }

    #[test]
    fn diff_workers_discard_superseded_results_and_report_disconnects() {
        let temp = TempRepository::new();
        let mut tab = RepoTab::new(Repository::open(&temp.path).unwrap());
        let context = eframe::egui::Context::default();
        let (old_sender, old_receiver) = mpsc::channel();
        tab.diff_receiver = Some(old_receiver);
        tab.set_diff("new selection".to_owned());
        assert!(old_sender.send(Ok("stale diff".to_owned())).is_err());
        tab.poll_selected_diff(&context);
        assert_eq!(tab.diff, "new selection");

        let (sender, receiver) = mpsc::channel();
        tab.diff_receiver = Some(receiver);
        sender.send(Ok("current diff".to_owned())).unwrap();
        tab.poll_selected_diff(&context);
        assert_eq!(tab.diff, "current diff");
        assert!(tab.diff_receiver.is_none());

        let (sender, receiver) = mpsc::channel();
        tab.diff_receiver = Some(receiver);
        drop(sender);
        tab.poll_selected_diff(&context);
        assert_eq!(tab.diff, "Diff worker stopped before returning a result.");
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
            expanded_worktrees: Vec::new(),
        };
        assert_eq!(read_session_file(&session_path).unwrap(), Some(initial));

        let updated = SavedSession {
            version: 3,
            repositories: vec!["C:\\Repos\\first".to_owned()],
            active_repository: "C:\\Repos\\first".to_owned(),
            story_overrides: vec![StoryAssignment {
                repository: "C:\\Repos\\first".to_owned(),
                story_id: "191750".to_owned(),
            }],
            group_by_story: true,
            expanded_worktrees: vec!["C:\\Repos\\first".to_owned()],
        };
        write_session_file(&session_path, &updated).unwrap();
        assert_eq!(read_session_file(&session_path).unwrap(), Some(updated));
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
            expanded_worktrees: vec![first_root.clone()],
        };
        write_session_file(&session_path, &session).unwrap();

        let restored = GitGuiApp::from_startup_paths(
            Vec::new(),
            first.path.clone(),
            Some(session_path.clone()),
        )
        .unwrap();
        assert_eq!(restored.tabs.len(), 2);
        assert_eq!(restored.active_tab, 1);
        assert_eq!(restored.tabs[1].repository.root(), second.path);
        assert_eq!(restored.tabs[0].story_override.as_deref(), Some("191750"));
        assert!(restored.tabs[0].worktrees_expanded);
        assert!(!restored.tabs[1].worktrees_expanded);
        assert!(restored.group_by_story);

        let command_line = GitGuiApp::from_startup_paths(
            vec![first.path.clone()],
            second.path.clone(),
            Some(session_path.clone()),
        )
        .unwrap();
        assert_eq!(command_line.tabs.len(), 1);
        assert_eq!(command_line.tabs[0].repository.root(), first.path);
        assert_eq!(command_line.tabs[0].story_override, None);
        assert!(!command_line.tabs[0].worktrees_expanded);
        assert!(!command_line.group_by_story);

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
            expanded_worktrees: vec![second_root.clone()],
        };
        write_session_file(&session_path, &stale_session).unwrap();
        let stale_restored =
            GitGuiApp::from_startup_paths(Vec::new(), first.path.clone(), Some(session_path))
                .unwrap();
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
        finish_operation(&mut tab);
        assert_eq!(tab.status_message, "Committed: first commit");
        assert!(tab.commit_message.is_empty());
        assert!(tab.statuses.is_empty());
        assert!(tab.commits_receiver.is_some());

        tab.commit_message = "nothing staged".to_owned();
        tab.execute(Action::Commit);
        finish_operation(&mut tab);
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

    fn finish_operation(tab: &mut RepoTab) {
        let outcome = tab
            .operation_receiver
            .take()
            .expect("a Git operation should be running")
            .recv_timeout(Duration::from_secs(20))
            .unwrap();
        tab.apply_operation_outcome(outcome);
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
            let output = Command::new("git")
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
            let output = Command::new("git")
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
