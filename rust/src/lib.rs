use std::ffi::OsStr;
use std::io::{self, Write};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Output, Stdio};

/// Creates a command for a console program that opens no console window when the
/// caller is a Windows GUI-subsystem process.
pub fn background_command(program: impl AsRef<OsStr>) -> Command {
    let mut command = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

fn git_command() -> Command {
    background_command("git")
}

/// A Git command for network operations; there is no terminal to answer credential prompts.
fn network_git_command() -> Command {
    let mut command = git_command();
    command.env("GIT_TERMINAL_PROMPT", "0");
    command
}

#[derive(Debug, Eq, PartialEq)]
pub struct FileStatus {
    pub path: PathBuf,
    pub index_status: char,
    pub worktree_status: char,
}

#[derive(Debug, Eq, PartialEq)]
pub struct CommitSummary {
    pub hash: String,
    pub short_hash: String,
    pub subject: String,
    pub author: String,
    pub date: String,
}

#[derive(Debug, Eq, PartialEq)]
pub struct RepositorySnapshot {
    pub head: String,
    pub statuses: Vec<FileStatus>,
    pub merge_in_progress: bool,
    pub upstream: Option<UpstreamStatus>,
    /// Git's prepared merge commit message, without comment lines, while a merge is in progress.
    pub merge_message: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UpstreamStatus {
    pub name: String,
    pub ahead: usize,
    pub behind: usize,
    /// The configured upstream branch no longer exists on the remote.
    pub gone: bool,
}

#[derive(Debug, Eq, PartialEq)]
pub struct WorktreeInfo {
    pub path: PathBuf,
    pub head: Option<String>,
    pub branch: Option<String>,
    pub detached: bool,
    pub bare: bool,
    pub locked: bool,
    pub lock_reason: Option<String>,
    pub prunable: bool,
    pub prunable_reason: Option<String>,
}

#[derive(Debug, Eq, PartialEq)]
pub enum MergeResult {
    Merged,
    Conflicts,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DiffOptions {
    pub context_lines: u8,
    pub ignore_whitespace: bool,
}

impl Default for DiffOptions {
    fn default() -> Self {
        Self {
            context_lines: 3,
            ignore_whitespace: false,
        }
    }
}

impl FileStatus {
    pub fn is_staged(&self) -> bool {
        !self.is_unmerged() && self.index_status != ' ' && self.index_status != '?'
    }

    pub fn is_unstaged(&self) -> bool {
        self.is_unmerged() || self.index_status == '?' || self.worktree_status != ' '
    }

    /// The path has an unresolved merge conflict (XY of DD, AU, UD, UA, DU, AA or UU).
    pub fn is_unmerged(&self) -> bool {
        matches!(
            (self.index_status, self.worktree_status),
            ('U', _) | (_, 'U') | ('A', 'A') | ('D', 'D')
        )
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ConflictSide {
    /// The current branch's version (index stage 2).
    Ours,
    /// The merged-in branch's version (index stage 3).
    Theirs,
}

pub struct Repository {
    root: PathBuf,
    git_dir: PathBuf,
}

impl Repository {
    pub fn open(path: impl AsRef<Path>) -> io::Result<Self> {
        let output = git_command()
            .args(["rev-parse", "--show-toplevel", "--absolute-git-dir"])
            .current_dir(path)
            .output()?;
        let output = checked_output(output, "locate repository")?;
        let path_output = String::from_utf8_lossy(&output.stdout);
        let paths: Vec<&str> = path_output.lines().collect();
        if paths.len() < 2 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Git did not return repository and git directory paths",
            ));
        }
        let root = PathBuf::from(paths[0]);
        let git_dir = PathBuf::from(paths[1]);

        Ok(Self { root, git_dir })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn head_label(&self) -> io::Result<String> {
        let branch = git_command()
            .args(["symbolic-ref", "--quiet", "--short", "HEAD"])
            .current_dir(&self.root)
            .output()?;
        if branch.status.success() {
            return Ok(String::from_utf8_lossy(&branch.stdout).trim().to_owned());
        }

        let commit = git_command()
            .args(["rev-parse", "--short", "HEAD"])
            .current_dir(&self.root)
            .output()?;
        let commit = checked_output(commit, "identify current commit")?;
        Ok(format!(
            "HEAD ({})",
            String::from_utf8_lossy(&commit.stdout).trim()
        ))
    }

    pub fn branches(&self) -> io::Result<Vec<String>> {
        let output = self.git_output([
            OsStr::new("for-each-ref"),
            OsStr::new("--format=%(refname:short)"),
            OsStr::new("refs/heads"),
        ])?;
        Ok(String::from_utf8_lossy(&output.stdout)
            .lines()
            .map(str::to_owned)
            .collect())
    }

    pub fn ado_organization(&self) -> io::Result<Option<String>> {
        let output = git_command()
            .args(["config", "--get-regexp", r"^remote\..*\.url$"])
            .current_dir(&self.root)
            .output()?;
        if !output.status.success() {
            if output.status.code() == Some(1) {
                return Ok(None);
            }
            return Err(io::Error::other(format!(
                "could not read repository remotes: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            )));
        }
        for line in String::from_utf8_lossy(&output.stdout).lines() {
            if let Some((_, remote)) = line.split_once(' ') {
                if let Some(organization) = ado_organization_from_remote(remote) {
                    return Ok(Some(organization));
                }
            }
        }
        Ok(None)
    }

    pub fn worktrees(&self) -> io::Result<Vec<WorktreeInfo>> {
        let output = git_command()
            .args(["worktree", "list", "--porcelain", "-z"])
            .current_dir(&self.root)
            .output()?;
        let output = checked_output(output, "list repository worktrees")?;
        parse_worktrees(&output.stdout)
    }

    pub fn recent_commits(&self, limit: usize) -> io::Result<Vec<CommitSummary>> {
        let limit = limit.clamp(1, 100).to_string();
        let output = git_command()
            .arg("log")
            .arg("-z")
            .arg(format!("--max-count={limit}"))
            .arg("--format=%H%x00%h%x00%s%x00%an%x00%as")
            .current_dir(&self.root)
            .output()?;
        let output = checked_output(output, "read commit history")?;
        let fields: Vec<&[u8]> = output
            .stdout
            .split(|byte| *byte == 0)
            .filter(|field| !field.is_empty())
            .collect();
        if fields.len() % 5 != 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "malformed git log output",
            ));
        }

        Ok(fields
            .chunks_exact(5)
            .map(|record| CommitSummary {
                hash: String::from_utf8_lossy(record[0]).into_owned(),
                short_hash: String::from_utf8_lossy(record[1]).into_owned(),
                subject: String::from_utf8_lossy(record[2]).into_owned(),
                author: String::from_utf8_lossy(record[3]).into_owned(),
                date: String::from_utf8_lossy(record[4]).trim().to_owned(),
            })
            .collect())
    }

    pub fn commit_diff(&self, hash: &str) -> io::Result<String> {
        let valid_hash =
            matches!(hash.len(), 40 | 64) && hash.bytes().all(|byte| byte.is_ascii_hexdigit());
        if !valid_hash {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "commit ID must be a full Git object hash",
            ));
        }

        let output = git_command()
            .args(["show", "--format=fuller", "--no-ext-diff", "--no-color"])
            .arg(hash)
            .current_dir(&self.root)
            .output()?;
        let output = checked_output(output, "read commit diff")?;
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    }

    pub fn switch_branch(&self, branch: &str) -> io::Result<()> {
        if !self.branches()?.iter().any(|name| name == branch) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "branch is not a local branch in this repository",
            ));
        }

        let output = git_command()
            .args(["switch", "--", branch])
            .current_dir(&self.root)
            .output()?;
        checked_output(output, "switch branches").map(|_| ())
    }

    pub fn create_and_switch_branch(&self, branch: &str) -> io::Result<()> {
        let branch = branch.trim();
        if branch.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "branch name must not be empty",
            ));
        }

        let validation = git_command()
            .args(["check-ref-format", "--branch", branch])
            .current_dir(&self.root)
            .output()?;
        checked_output(validation, "validate branch name")?;

        let output = git_command()
            .arg("switch")
            .arg(format!("--create={branch}"))
            .current_dir(&self.root)
            .output()?;
        checked_output(output, "create and switch branch").map(|_| ())
    }

    pub fn delete_branch(&self, branch: &str) -> io::Result<()> {
        if self.head_label()? == branch {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "cannot delete the current branch",
            ));
        }
        if !self.branches()?.iter().any(|name| name == branch) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "branch is not a local branch in this repository",
            ));
        }

        let output = git_command()
            .args(["branch", "-d", "--"])
            .arg(branch)
            .current_dir(&self.root)
            .output()?;
        checked_output(output, "delete branch").map(|_| ())
    }

    pub fn merge_in_progress(&self) -> io::Result<bool> {
        Ok(self.git_dir.join("MERGE_HEAD").is_file())
    }

    pub fn abort_merge(&self) -> io::Result<()> {
        if !self.merge_in_progress()? {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "no merge is in progress",
            ));
        }

        let output = git_command()
            .args(["merge", "--abort"])
            .current_dir(&self.root)
            .output()?;
        checked_output(output, "abort merge").map(|_| ())
    }

    pub fn merge_branch(&self, branch: &str) -> io::Result<MergeResult> {
        if self.head_label()? == branch {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "cannot merge the current branch into itself",
            ));
        }
        if !self.branches()?.iter().any(|name| name == branch) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "branch is not a local branch in this repository",
            ));
        }

        let output = git_command()
            .args(["merge", "--no-edit", "--"])
            .arg(branch)
            .current_dir(&self.root)
            .output()?;
        if output.status.success() {
            Ok(MergeResult::Merged)
        } else if self.merge_in_progress()? {
            Ok(MergeResult::Conflicts)
        } else {
            Err(io::Error::other(format!(
                "could not merge branch: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            )))
        }
    }

    pub fn status(&self) -> io::Result<Vec<FileStatus>> {
        let output = self.git_output([
            OsStr::new("-c"),
            OsStr::new("core.quotepath=false"),
            OsStr::new("status"),
            OsStr::new("--porcelain=v1"),
            OsStr::new("-z"),
            OsStr::new("--untracked-files=all"),
        ])?;
        let mut statuses = parse_status(&output.stdout)?;
        statuses.sort_by(|left, right| left.path.cmp(&right.path));
        Ok(statuses)
    }

    pub fn snapshot(&self) -> io::Result<RepositorySnapshot> {
        let output = git_command()
            .args([
                "-c",
                "core.quotepath=false",
                "status",
                "--porcelain=v2",
                "--branch",
                "-z",
                "--untracked-files=all",
            ])
            .current_dir(&self.root)
            .output()?;
        let output = checked_output(output, "read repository snapshot")?;
        let (head, mut statuses, upstream) = parse_status_v2(&output.stdout)?;
        statuses.sort_by(|left, right| left.path.cmp(&right.path));
        let merge_in_progress = self.git_dir.join("MERGE_HEAD").is_file();
        let merge_message = if merge_in_progress {
            self.merge_message()
        } else {
            None
        };
        Ok(RepositorySnapshot {
            head,
            statuses,
            merge_in_progress,
            upstream,
            merge_message,
        })
    }

    fn merge_message(&self) -> Option<String> {
        let message = std::fs::read_to_string(self.git_dir.join("MERGE_MSG")).ok()?;
        let message = message
            .lines()
            .filter(|line| !line.starts_with('#'))
            .collect::<Vec<_>>()
            .join("\n");
        let message = message.trim();
        (!message.is_empty()).then(|| message.to_owned())
    }

    /// Resolves a conflicted path with one side's version and marks it resolved. If that
    /// side deleted the file, the resolution deletes it too.
    pub fn resolve_conflict(&self, path: impl AsRef<Path>, side: ConflictSide) -> io::Result<()> {
        let path = path.as_ref();
        validate_repo_relative(path)?;
        let stages = self.unmerged_stages(path)?;
        if stages.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "file has no unresolved conflict",
            ));
        }
        let (stage, flag) = match side {
            ConflictSide::Ours => (b'2', "--ours"),
            ConflictSide::Theirs => (b'3', "--theirs"),
        };
        if stages.contains(&stage) {
            let output = git_command()
                .args(["checkout", flag, "--"])
                .arg(path)
                .current_dir(&self.root)
                .output()?;
            checked_output(output, "check out conflict version")?;
            self.git_path_operation("add", path)
        } else {
            let output = git_command()
                .args(["rm", "--quiet", "--"])
                .arg(path)
                .current_dir(&self.root)
                .output()?;
            checked_output(output, "resolve conflict by deletion").map(|_| ())
        }
    }

    /// Returns the index stage numbers (`b'1'` base, `b'2'` ours, `b'3'` theirs) present for
    /// an unmerged path.
    fn unmerged_stages(&self, path: &Path) -> io::Result<Vec<u8>> {
        let output = git_command()
            .args(["ls-files", "--unmerged", "-z", "--"])
            .arg(path)
            .current_dir(&self.root)
            .output()?;
        let output = checked_output(output, "list conflict stages")?;
        let mut stages = Vec::new();
        for record in output.stdout.split(|byte| *byte == 0) {
            let Some(tab) = record.iter().position(|byte| *byte == b'\t') else {
                continue;
            };
            if path_from_git_bytes(&record[tab + 1..])? != path {
                continue;
            }
            if let Some(stage) = record[..tab].rsplit(|byte| *byte == b' ').next() {
                stages.extend_from_slice(stage);
            }
        }
        Ok(stages)
    }

    /// Whether the working-tree file still contains Git conflict markers.
    pub fn has_conflict_markers(&self, path: impl AsRef<Path>) -> io::Result<bool> {
        validate_repo_relative(path.as_ref())?;
        let file = self.root.join(path);
        if !file.is_file() {
            return Ok(false);
        }
        let bytes = std::fs::read(file)?;
        Ok(bytes
            .split(|byte| *byte == b'\n')
            .any(|line| line.starts_with(b"<<<<<<< ") || line.starts_with(b">>>>>>> ")))
    }

    pub fn remotes(&self) -> io::Result<Vec<String>> {
        let output = self.git_output(["remote"])?;
        Ok(String::from_utf8_lossy(&output.stdout)
            .lines()
            .map(str::to_owned)
            .collect())
    }

    fn require_remote(&self, remote: &str) -> io::Result<()> {
        if self.remotes()?.iter().any(|name| name == remote) {
            Ok(())
        } else {
            Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "remote is not configured in this repository",
            ))
        }
    }

    pub fn fetch(&self, remote: &str, prune: bool) -> io::Result<()> {
        self.require_remote(remote)?;
        let mut command = network_git_command();
        command.arg("fetch");
        if prune {
            command.arg("--prune");
        }
        let output = command
            .arg("--")
            .arg(remote)
            .current_dir(&self.root)
            .output()?;
        checked_output(output, "fetch").map(|_| ())
    }

    /// Fetches and merges the upstream branch only when that is a fast-forward.
    pub fn pull_fast_forward(&self) -> io::Result<()> {
        let output = network_git_command()
            .args(["pull", "--ff-only", "--no-rebase"])
            .current_dir(&self.root)
            .output()?;
        checked_output(output, "pull").map(|_| ())
    }

    /// Pushes the current branch to the branch of the same name on `remote` and returns
    /// the branch name.
    pub fn push_current_branch(&self, remote: &str, set_upstream: bool) -> io::Result<String> {
        self.require_remote(remote)?;
        let branch = git_command()
            .args(["symbolic-ref", "--quiet", "--short", "HEAD"])
            .current_dir(&self.root)
            .output()?;
        if !branch.status.success() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "cannot push a detached HEAD",
            ));
        }
        let branch = String::from_utf8_lossy(&branch.stdout).trim().to_owned();
        let mut command = network_git_command();
        command.arg("push");
        if set_upstream {
            command.arg("--set-upstream");
        }
        let output = command
            .args(["--", remote, "HEAD"])
            .current_dir(&self.root)
            .output()?;
        checked_output(output, "push").map(|_| branch)
    }

    pub fn diff(&self, path: impl AsRef<Path>, staged: bool) -> io::Result<String> {
        self.diff_with_options(path, staged, DiffOptions::default())
    }

    pub fn diff_with_options(
        &self,
        path: impl AsRef<Path>,
        staged: bool,
        options: DiffOptions,
    ) -> io::Result<String> {
        validate_repo_relative(path.as_ref())?;
        let mut command = git_command();
        command
            .args(["--no-pager", "diff", "--no-ext-diff", "--no-color"])
            .current_dir(&self.root);
        command.arg(format!("--unified={}", options.context_lines.min(20)));
        if options.ignore_whitespace {
            command.arg("--ignore-all-space");
        }
        if staged {
            command.arg("--cached");
        }
        let output = command.arg("--").arg(path.as_ref()).output()?;
        let output = checked_output(output, "read diff")?;
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    }

    pub fn apply_diff_hunk(
        &self,
        path: impl AsRef<Path>,
        hunk_index: usize,
        unstage: bool,
    ) -> io::Result<()> {
        let path = path.as_ref();
        validate_repo_relative(path)?;
        if !unstage
            && self
                .status()?
                .iter()
                .any(|status| status.path == path && status.index_status == '?')
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "untracked files must be staged as a whole file",
            ));
        }

        let patch = patch_for_hunk(&self.diff(path, unstage)?, hunk_index)?;
        let mut command = git_command();
        command
            .args(["apply", "--cached"])
            .current_dir(&self.root)
            .stdin(Stdio::piped());
        if unstage {
            command.arg("--reverse");
        }
        let mut child = command.spawn()?;
        child
            .stdin
            .take()
            .ok_or_else(|| io::Error::other("could not open git apply input"))?
            .write_all(patch.as_bytes())?;
        checked_output(child.wait_with_output()?, "apply diff hunk to index").map(|_| ())
    }

    pub fn apply_diff_line(
        &self,
        path: impl AsRef<Path>,
        change_index: usize,
        expected_line: &str,
        unstage: bool,
    ) -> io::Result<()> {
        let path = path.as_ref();
        validate_repo_relative(path)?;
        if !unstage
            && self
                .status()?
                .iter()
                .any(|status| status.path == path && status.index_status == '?')
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "untracked files must be staged as a whole file",
            ));
        }

        let diff = self.zero_context_diff(path, unstage)?;
        let patch = patch_for_change_line(&diff, change_index, unstage)?;
        if patch.lines().last() != Some(expected_line) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "selected line changed; refresh the diff and try again",
            ));
        }

        let mut command = git_command();
        command
            .args(["apply", "--cached", "--unidiff-zero"])
            .current_dir(&self.root)
            .stdin(Stdio::piped());
        if unstage {
            command.arg("--reverse");
        }
        let mut child = command.spawn()?;
        child
            .stdin
            .take()
            .ok_or_else(|| io::Error::other("could not open git apply input"))?
            .write_all(patch.as_bytes())?;
        checked_output(child.wait_with_output()?, "apply diff line to index").map(|_| ())
    }

    pub fn revert_diff_line(
        &self,
        path: impl AsRef<Path>,
        change_index: usize,
        expected_line: &str,
    ) -> io::Result<()> {
        let path = path.as_ref();
        validate_repo_relative(path)?;
        if self
            .status()?
            .iter()
            .any(|status| status.path == path && status.index_status == '?')
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "untracked files cannot be reverted line by line",
            ));
        }

        let diff = self.zero_context_diff(path, false)?;
        let patch = patch_for_change_line(&diff, change_index, true)?;
        if patch.lines().last() != Some(expected_line) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "selected line changed; refresh the diff and try again",
            ));
        }

        let mut child = git_command()
            .args(["apply", "--reverse", "--unidiff-zero"])
            .current_dir(&self.root)
            .stdin(Stdio::piped())
            .spawn()?;
        child
            .stdin
            .take()
            .ok_or_else(|| io::Error::other("could not open git apply input"))?
            .write_all(patch.as_bytes())?;
        checked_output(child.wait_with_output()?, "revert diff line").map(|_| ())
    }

    pub fn untracked_diff(&self, path: impl AsRef<Path>) -> io::Result<String> {
        self.untracked_diff_with_options(path, DiffOptions::default())
    }

    pub fn untracked_diff_with_options(
        &self,
        path: impl AsRef<Path>,
        options: DiffOptions,
    ) -> io::Result<String> {
        validate_repo_relative(path.as_ref())?;
        let mut command = git_command();
        command
            .args([
                "--no-pager",
                "diff",
                "--no-index",
                "--no-ext-diff",
                "--no-color",
            ])
            .arg(format!("--unified={}", options.context_lines.min(20)));
        if options.ignore_whitespace {
            command.arg("--ignore-all-space");
        }
        let output = command
            .args(["--", "/dev/null"])
            .arg(path.as_ref())
            .current_dir(&self.root)
            .output()?;
        let has_diff = output.status.code() == Some(1) && !output.stdout.is_empty();
        if !output.status.success() && !has_diff {
            return Err(io::Error::other(format!(
                "could not read untracked diff: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            )));
        }
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    }

    pub fn discard_worktree(&self, path: impl AsRef<Path>) -> io::Result<()> {
        validate_repo_relative(path.as_ref())?;
        let tracked = git_command()
            .args(["ls-files", "--error-unmatch", "--"])
            .arg(path.as_ref())
            .current_dir(&self.root)
            .output()?
            .status
            .success();
        let output = if tracked {
            git_command()
                .args(["restore", "--worktree", "--"])
                .arg(path.as_ref())
                .current_dir(&self.root)
                .output()?
        } else {
            git_command()
                .args(["clean", "-f", "--"])
                .arg(path.as_ref())
                .current_dir(&self.root)
                .output()?
        };
        checked_output(output, "discard worktree changes").map(|_| ())
    }

    pub fn stage(&self, path: impl AsRef<Path>) -> io::Result<()> {
        validate_repo_relative(path.as_ref())?;
        self.git_path_operation("add", path.as_ref())
    }

    pub fn stage_all(&self) -> io::Result<()> {
        let output = git_command()
            .args(["add", "--all"])
            .current_dir(&self.root)
            .output()?;
        checked_output(output, "stage all changes").map(|_| ())
    }

    pub fn unstage(&self, path: impl AsRef<Path>) -> io::Result<()> {
        validate_repo_relative(path.as_ref())?;
        let has_head = git_command()
            .args(["rev-parse", "--verify", "--quiet", "HEAD"])
            .current_dir(&self.root)
            .output()?
            .status
            .success();
        let output = if has_head {
            git_command()
                .args(["reset", "--quiet", "HEAD", "--"])
                .arg(path.as_ref())
                .current_dir(&self.root)
                .output()?
        } else {
            git_command()
                .args(["rm", "--cached", "--force", "--"])
                .arg(path.as_ref())
                .current_dir(&self.root)
                .output()?
        };
        checked_output(output, "unstage file").map(|_| ())
    }

    pub fn unstage_all(&self) -> io::Result<()> {
        if !self.status()?.iter().any(FileStatus::is_staged) {
            return Ok(());
        }

        let has_head = git_command()
            .args(["rev-parse", "--verify", "--quiet", "HEAD"])
            .current_dir(&self.root)
            .output()?
            .status
            .success();
        let output = if has_head {
            git_command()
                .args(["reset", "--quiet", "HEAD", "--", "."])
                .current_dir(&self.root)
                .output()?
        } else {
            git_command()
                .args(["rm", "--cached", "--force", "-r", "--", "."])
                .current_dir(&self.root)
                .output()?
        };
        checked_output(output, "unstage all changes").map(|_| ())
    }

    pub fn commit(&self, message: &str, amend: bool) -> io::Result<String> {
        if message.trim().is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "commit message must not be empty",
            ));
        }
        let message = message.replace("\r\n", "\n").replace('\r', "\n");

        let mut command = git_command();
        command.arg("commit");
        if amend {
            command.arg("--amend");
        }
        let output = command
            .arg("-m")
            .arg(&message)
            .current_dir(&self.root)
            .output()?;
        let output = checked_output(output, "commit changes")?;
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
    }

    pub fn last_commit_message(&self) -> io::Result<String> {
        let has_head = git_command()
            .args(["rev-parse", "--verify", "--quiet", "HEAD"])
            .current_dir(&self.root)
            .output()?
            .status
            .success();
        if !has_head {
            return Ok(String::new());
        }

        let output = self.git_output([
            OsStr::new("log"),
            OsStr::new("-1"),
            OsStr::new("--format=%B"),
        ])?;
        Ok(String::from_utf8_lossy(&output.stdout)
            .trim_end()
            .to_owned())
    }

    fn git_path_operation(&self, operation: &str, path: &Path) -> io::Result<()> {
        let output = git_command()
            .arg(operation)
            .arg("--")
            .arg(path)
            .current_dir(&self.root)
            .output()?;
        checked_output(output, "stage file").map(|_| ())
    }

    fn zero_context_diff(&self, path: &Path, staged: bool) -> io::Result<String> {
        let mut command = git_command();
        command
            .args([
                "--no-pager",
                "diff",
                "--no-ext-diff",
                "--no-color",
                "--unified=0",
            ])
            .current_dir(&self.root);
        if staged {
            command.arg("--cached");
        }
        let output = command.arg("--").arg(path).output()?;
        let output = checked_output(output, "read zero-context diff")?;
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    }

    fn git_output<I, S>(&self, args: I) -> io::Result<Output>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        let output = git_command().args(args).current_dir(&self.root).output()?;
        checked_output(output, "run Git command")
    }
}

fn validate_repo_relative(path: &Path) -> io::Result<()> {
    if path.as_os_str().is_empty()
        || path.is_absolute()
        || path.components().any(|component| {
            matches!(
                component,
                Component::ParentDir | Component::RootDir | Component::Prefix(_)
            )
        })
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "path must be a non-empty path relative to the repository",
        ));
    }
    Ok(())
}

fn patch_for_hunk(diff: &str, hunk_index: usize) -> io::Result<String> {
    let lines: Vec<&str> = diff.split_inclusive('\n').collect();
    let hunk_starts: Vec<usize> = lines
        .iter()
        .enumerate()
        .filter_map(|(index, line)| line.starts_with("@@ ").then_some(index))
        .collect();
    let Some(&first_hunk) = hunk_starts.first() else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "diff does not contain text hunks",
        ));
    };
    let Some(&selected_hunk) = hunk_starts.get(hunk_index) else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "hunk index is outside the diff",
        ));
    };
    let end = hunk_starts
        .get(hunk_index + 1)
        .copied()
        .unwrap_or(lines.len());

    let mut patch = lines[..first_hunk].concat();
    patch.push_str(&lines[selected_hunk..end].concat());
    Ok(patch)
}

fn patch_for_change_line(diff: &str, change_index: usize, reverse: bool) -> io::Result<String> {
    let lines: Vec<&str> = diff.split_inclusive('\n').collect();
    let hunk_starts: Vec<usize> = lines
        .iter()
        .enumerate()
        .filter_map(|(index, line)| line.starts_with("@@ ").then_some(index))
        .collect();
    let Some(&first_hunk) = hunk_starts.first() else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "diff does not contain text changes",
        ));
    };
    let header = lines[..first_hunk].concat();
    let mut current_change = 0;

    for (hunk_number, &hunk_start) in hunk_starts.iter().enumerate() {
        let Some((old_start, old_count, new_start, new_count)) =
            parse_hunk_ranges(lines[hunk_start])
        else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "malformed Git diff hunk header",
            ));
        };
        let hunk_end = hunk_starts
            .get(hunk_number + 1)
            .copied()
            .unwrap_or(lines.len());
        let mut old_line = old_start;
        let mut new_line = if new_count == 0 {
            new_start + 1
        } else {
            new_start
        };

        for line in lines[hunk_start + 1..hunk_end].iter().copied() {
            // git apply places zero-context hunks using the target side of the header.
            if line.starts_with('-') {
                if current_change == change_index {
                    let target = if reverse { new_line } else { old_line };
                    let patch_header =
                        format!("@@ -{target},1 +{},0 @@\n", target.saturating_sub(1));
                    return Ok(format!("{header}{patch_header}{line}"));
                }
                old_line += 1;
                current_change += 1;
            } else if line.starts_with('+') {
                if current_change == change_index {
                    // Unstaged deletions stay, so the added line goes after the whole old block.
                    let target = if reverse {
                        new_line
                    } else if old_count == 0 {
                        old_start + 1
                    } else {
                        old_start + old_count
                    };
                    let patch_header = format!("@@ -{},0 +{target},1 @@\n", target - 1);
                    return Ok(format!("{header}{patch_header}{line}"));
                }
                new_line += 1;
                current_change += 1;
            } else if line.starts_with(' ') {
                old_line += 1;
                new_line += 1;
            }
        }
    }

    Err(io::Error::new(
        io::ErrorKind::InvalidInput,
        "change index is outside the diff",
    ))
}

fn parse_hunk_ranges(line: &str) -> Option<(usize, usize, usize, usize)> {
    let header = line.strip_prefix("@@ ")?.split_once(" @@")?.0;
    let mut ranges = header.split_whitespace();
    let (old_start, old_count) = parse_hunk_range(ranges.next()?, '-')?;
    let (new_start, new_count) = parse_hunk_range(ranges.next()?, '+')?;
    Some((old_start, old_count, new_start, new_count))
}

fn parse_hunk_range(range: &str, sign: char) -> Option<(usize, usize)> {
    let range = range.strip_prefix(sign)?;
    match range.split_once(',') {
        Some((start, count)) => Some((start.parse().ok()?, count.parse().ok()?)),
        None => Some((range.parse().ok()?, 1)),
    }
}

fn ado_organization_from_remote(remote: &str) -> Option<String> {
    let remote = remote.strip_suffix(".git").unwrap_or(remote);
    if let Some(path) = remote.strip_prefix("https://dev.azure.com/") {
        let organization = path.split('/').next()?;
        return valid_ado_organization(organization)
            .then(|| format!("https://dev.azure.com/{organization}"));
    }
    if let Some(path) = remote.strip_prefix("https://") {
        let host = path.split('/').next()?;
        if let Some(organization) = host.strip_suffix(".visualstudio.com") {
            return valid_ado_organization(organization)
                .then(|| format!("https://{organization}.visualstudio.com"));
        }
    }
    for prefix in [
        "git@ssh.dev.azure.com:v3/",
        "ssh://git@ssh.dev.azure.com/v3/",
    ] {
        if let Some(path) = remote.strip_prefix(prefix) {
            let organization = path.split('/').next()?;
            return valid_ado_organization(organization)
                .then(|| format!("https://dev.azure.com/{organization}"));
        }
    }
    None
}

fn valid_ado_organization(organization: &str) -> bool {
    !organization.is_empty()
        && organization
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
}

#[derive(Default)]
struct WorktreeRecord {
    path: Option<PathBuf>,
    head: Option<String>,
    branch: Option<String>,
    detached: bool,
    bare: bool,
    locked: bool,
    lock_reason: Option<String>,
    prunable: bool,
    prunable_reason: Option<String>,
}

fn parse_worktrees(bytes: &[u8]) -> io::Result<Vec<WorktreeInfo>> {
    let mut worktrees = Vec::new();
    let mut current: Option<WorktreeRecord> = None;
    for field in bytes.split(|byte| *byte == 0) {
        if field.is_empty() {
            if let Some(record) = current.take() {
                push_worktree_record(record, &mut worktrees)?;
            }
            continue;
        }
        let separator = field.iter().position(|byte| *byte == b' ');
        let (key, value) = match separator {
            Some(index) => (&field[..index], &field[index + 1..]),
            None => (field, &[][..]),
        };
        if key == b"worktree" {
            if let Some(record) = current.take() {
                push_worktree_record(record, &mut worktrees)?;
            }
            current = Some(WorktreeRecord {
                path: Some(path_from_git_bytes(value)?),
                ..WorktreeRecord::default()
            });
            continue;
        }
        let Some(record) = current.as_mut() else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "worktree metadata appeared before a worktree path",
            ));
        };
        match key {
            b"HEAD" => record.head = Some(String::from_utf8_lossy(value).into_owned()),
            b"branch" => {
                let branch = String::from_utf8_lossy(value);
                record.branch = Some(
                    branch
                        .strip_prefix("refs/heads/")
                        .unwrap_or(&branch)
                        .to_owned(),
                );
            }
            b"detached" => record.detached = true,
            b"bare" => record.bare = true,
            b"locked" => {
                record.locked = true;
                record.lock_reason =
                    (!value.is_empty()).then(|| String::from_utf8_lossy(value).into_owned());
            }
            b"prunable" => {
                record.prunable = true;
                record.prunable_reason =
                    (!value.is_empty()).then(|| String::from_utf8_lossy(value).into_owned());
            }
            _ => {}
        }
    }
    if let Some(record) = current {
        push_worktree_record(record, &mut worktrees)?;
    }
    Ok(worktrees)
}

fn push_worktree_record(
    record: WorktreeRecord,
    worktrees: &mut Vec<WorktreeInfo>,
) -> io::Result<()> {
    let path = record.path.ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            "worktree entry omitted its path",
        )
    })?;
    worktrees.push(WorktreeInfo {
        path,
        head: record.head,
        branch: record.branch,
        detached: record.detached,
        bare: record.bare,
        locked: record.locked,
        lock_reason: record.lock_reason,
        prunable: record.prunable,
        prunable_reason: record.prunable_reason,
    });
    Ok(())
}

fn parse_status(bytes: &[u8]) -> io::Result<Vec<FileStatus>> {
    let records: Vec<&[u8]> = bytes.split(|byte| *byte == 0).collect();
    let mut statuses = Vec::new();
    let mut index = 0;

    while index < records.len() {
        let record = records[index];
        index += 1;
        if record.is_empty() {
            continue;
        }
        if record.len() < 4 || record[2] != b' ' {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "malformed git status record",
            ));
        }

        let path = path_from_git_bytes(&record[3..])?;
        statuses.push(FileStatus {
            path,
            index_status: record[0] as char,
            worktree_status: record[1] as char,
        });

        if matches!(record[0], b'R' | b'C') || matches!(record[1], b'R' | b'C') {
            index += 1;
        }
    }

    Ok(statuses)
}

type StatusV2 = (String, Vec<FileStatus>, Option<UpstreamStatus>);

fn parse_status_v2(bytes: &[u8]) -> io::Result<StatusV2> {
    let records: Vec<&[u8]> = bytes.split(|byte| *byte == 0).collect();
    let mut branch_head = None;
    let mut branch_oid = None;
    let mut upstream_name = None;
    let mut ahead_behind = None;
    let mut statuses = Vec::new();
    let mut index = 0;

    while index < records.len() {
        let record = records[index];
        index += 1;
        if record.is_empty() {
            continue;
        }
        if let Some(value) = record.strip_prefix(b"# branch.head ") {
            branch_head = Some(String::from_utf8_lossy(value).into_owned());
            continue;
        }
        if let Some(value) = record.strip_prefix(b"# branch.oid ") {
            branch_oid = Some(String::from_utf8_lossy(value).into_owned());
            continue;
        }
        if let Some(value) = record.strip_prefix(b"# branch.upstream ") {
            upstream_name = Some(String::from_utf8_lossy(value).into_owned());
            continue;
        }
        if let Some(value) = record.strip_prefix(b"# branch.ab ") {
            ahead_behind = parse_ahead_behind(&String::from_utf8_lossy(value));
            continue;
        }
        if record.starts_with(b"# ") {
            continue;
        }

        match record.first() {
            Some(b'?') => {
                if record.get(1) != Some(&b' ') {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "malformed untracked status record",
                    ));
                }
                statuses.push(FileStatus {
                    path: path_from_git_bytes(&record[2..])?,
                    index_status: '?',
                    worktree_status: '?',
                });
            }
            Some(b'1') | Some(b'2') | Some(b'u') => {
                let field_count = match record[0] {
                    b'1' => 9,
                    b'2' => 10,
                    b'u' => 11,
                    _ => unreachable!(),
                };
                let fields = split_status_fields(record, field_count)?;
                let xy = fields[1];
                if xy.len() != 2 {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "malformed status XY field",
                    ));
                }
                let path_index = field_count - 1;
                statuses.push(FileStatus {
                    path: path_from_git_bytes(fields[path_index])?,
                    index_status: porcelain_status_char(xy[0]),
                    worktree_status: porcelain_status_char(xy[1]),
                });
                if record[0] == b'2' {
                    index += 1;
                }
            }
            _ => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "unknown git status record",
                ));
            }
        }
    }

    let branch_head = branch_head.ok_or_else(|| {
        io::Error::new(io::ErrorKind::InvalidData, "git status omitted branch head")
    })?;
    let head = if branch_head == "(detached)" {
        let oid = branch_oid.unwrap_or_default();
        format!("HEAD ({})", &oid[..oid.len().min(7)])
    } else {
        branch_head
    };
    let upstream = upstream_name.map(|name| {
        let (ahead, behind) = ahead_behind.unwrap_or((0, 0));
        UpstreamStatus {
            name,
            ahead,
            behind,
            gone: ahead_behind.is_none(),
        }
    });

    Ok((head, statuses, upstream))
}

fn parse_ahead_behind(value: &str) -> Option<(usize, usize)> {
    let (ahead, behind) = value.split_once(' ')?;
    Some((
        ahead.strip_prefix('+')?.parse().ok()?,
        behind.strip_prefix('-')?.parse().ok()?,
    ))
}

fn porcelain_status_char(value: u8) -> char {
    if value == b'.' { ' ' } else { value as char }
}

fn split_status_fields(record: &[u8], count: usize) -> io::Result<Vec<&[u8]>> {
    let mut fields = Vec::with_capacity(count);
    let mut remaining = record;
    for _ in 1..count {
        let Some(separator) = remaining.iter().position(|byte| *byte == b' ') else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "malformed git status record",
            ));
        };
        fields.push(&remaining[..separator]);
        remaining = &remaining[separator + 1..];
    }
    fields.push(remaining);
    Ok(fields)
}

#[cfg(unix)]
fn path_from_git_bytes(bytes: &[u8]) -> io::Result<PathBuf> {
    use std::os::unix::ffi::OsStringExt;
    Ok(PathBuf::from(std::ffi::OsString::from_vec(bytes.to_vec())))
}

#[cfg(windows)]
fn path_from_git_bytes(bytes: &[u8]) -> io::Result<PathBuf> {
    let path = String::from_utf8(bytes.to_vec())
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    Ok(PathBuf::from(path))
}

#[cfg(not(any(unix, windows)))]
fn path_from_git_bytes(bytes: &[u8]) -> io::Result<PathBuf> {
    let path = String::from_utf8(bytes.to_vec())
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    Ok(PathBuf::from(path))
}

fn checked_output(output: Output, operation: &str) -> io::Result<Output> {
    if output.status.success() {
        Ok(output)
    } else {
        Err(io::Error::other(format!(
            "could not {operation}: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn parses_status_records_and_renames() {
        let statuses = parse_status(
            b" M file with space.txt\0?? new.txt\0R  renamed name.txt\0old name.txt\0",
        )
        .unwrap();

        assert_eq!(statuses.len(), 3);
        assert_eq!(statuses[0].index_status, ' ');
        assert_eq!(statuses[0].worktree_status, 'M');
        assert_eq!(statuses[0].path, PathBuf::from("file with space.txt"));
        assert_eq!(statuses[2].index_status, 'R');
        assert_eq!(statuses[2].path, PathBuf::from("renamed name.txt"));
    }

    #[test]
    fn recognizes_supported_ado_remotes_and_ignores_other_hosts() {
        assert_eq!(
            ado_organization_from_remote(
                "https://dev.azure.com/example_org/Project/_git/repository.git"
            ),
            Some("https://dev.azure.com/example_org".to_owned())
        );
        assert_eq!(
            ado_organization_from_remote(
                "https://example-org.visualstudio.com/Project/_git/repository"
            ),
            Some("https://example-org.visualstudio.com".to_owned())
        );
        assert_eq!(
            ado_organization_from_remote("git@ssh.dev.azure.com:v3/example-org/Project/repository"),
            Some("https://dev.azure.com/example-org".to_owned())
        );
        assert_eq!(
            ado_organization_from_remote("https://github.com/example/repository.git"),
            None
        );
        assert_eq!(
            ado_organization_from_remote("https://dev.azure.com/invalid.org/Project/_git/repo"),
            None
        );

        let temp = TempRepository::new();
        temp.git(["init", "-q"]);
        temp.git([
            "remote",
            "add",
            "origin",
            "https://github.com/example/repository.git",
        ]);
        temp.git([
            "remote",
            "add",
            "azure",
            "https://dev.azure.com/example-org/Project/_git/repository",
        ]);
        let repository = Repository::open(&temp.path).unwrap();
        assert_eq!(
            repository.ado_organization().unwrap(),
            Some("https://dev.azure.com/example-org".to_owned())
        );
    }

    #[test]
    fn classifies_staged_and_unstaged_changes() {
        let statuses =
            parse_status(b"M  staged.txt\0 M unstaged.txt\0MM both.txt\0?? new.txt\0").unwrap();

        assert!(statuses[0].is_staged());
        assert!(!statuses[0].is_unstaged());
        assert!(!statuses[1].is_staged());
        assert!(statuses[1].is_unstaged());
        assert!(statuses[2].is_staged());
        assert!(statuses[2].is_unstaged());
        assert!(!statuses[3].is_staged());
        assert!(statuses[3].is_unstaged());
    }

    #[test]
    fn repository_instances_keep_multiple_worktree_statuses_separate() {
        let first = TempRepository::new();
        first.git(["init", "-q"]);
        first.git(["config", "user.name", "Rust Git GUI Test"]);
        first.git(["config", "user.email", "rust-git-gui@example.invalid"]);
        fs::write(first.path.join("tracked.txt"), "first repository\n").unwrap();
        first.git(["add", "tracked.txt"]);
        first.git(["commit", "-qm", "initial"]);

        let second = TempRepository::new();
        second.git(["init", "-q"]);
        second.git(["config", "user.name", "Rust Git GUI Test"]);
        second.git(["config", "user.email", "rust-git-gui@example.invalid"]);
        fs::write(second.path.join("tracked.txt"), "second repository\n").unwrap();
        second.git(["add", "tracked.txt"]);
        second.git(["commit", "-qm", "initial"]);

        let first_repository = Repository::open(&first.path).unwrap();
        let second_repository = Repository::open(&second.path).unwrap();
        fs::write(first.path.join("tracked.txt"), "changed first repository\n").unwrap();

        let first_snapshot = first_repository.snapshot().unwrap();
        let second_snapshot = second_repository.snapshot().unwrap();
        assert_eq!(first_snapshot.statuses.len(), 1);
        assert_eq!(
            first_snapshot.statuses[0].path,
            PathBuf::from("tracked.txt")
        );
        assert!(second_snapshot.statuses.is_empty());
        assert_ne!(first_repository.root(), second_repository.root());
    }

    #[test]
    fn lists_linked_worktrees_with_paths_branches_and_lock_reasons() {
        let temp = TempRepository::new();
        temp.git(["init", "-q"]);
        temp.git(["config", "user.name", "Rust Git GUI Test"]);
        temp.git(["config", "user.email", "rust-git-gui@example.invalid"]);
        fs::write(temp.path.join("tracked.txt"), "contents\n").unwrap();
        temp.git(["add", "tracked.txt"]);
        temp.git(["commit", "-qm", "initial"]);

        let repository = Repository::open(&temp.path).unwrap();
        let linked_path = temp
            .path
            .with_file_name(format!("worktree with spaces-{}", std::process::id()));
        let linked_path = linked_path.to_string_lossy().into_owned();
        temp.git([
            "worktree",
            "add",
            "-q",
            "-b",
            "feature/linked",
            linked_path.as_str(),
        ]);
        temp.git([
            "worktree",
            "lock",
            "--reason",
            "keep this worktree",
            linked_path.as_str(),
        ]);

        let worktrees = repository.worktrees().unwrap();
        assert_eq!(worktrees.len(), 2);
        let main = worktrees
            .iter()
            .find(|worktree| worktree.path == temp.path)
            .unwrap();
        assert_eq!(
            main.branch.as_deref(),
            Some(repository.head_label().unwrap().as_str())
        );
        let linked = worktrees
            .iter()
            .find(|worktree| worktree.path == PathBuf::from(&linked_path))
            .unwrap();
        assert_eq!(linked.branch.as_deref(), Some("feature/linked"));
        assert!(linked.locked);
        assert_eq!(linked.lock_reason.as_deref(), Some("keep this worktree"));

        temp.git(["worktree", "unlock", linked_path.as_str()]);
        temp.git(["worktree", "remove", "--force", linked_path.as_str()]);
    }

    #[test]
    fn diff_options_change_preview_without_mutating_the_repository() {
        let temp = TempRepository::new();
        temp.git(["init", "-q"]);
        temp.git(["config", "user.name", "Rust Git GUI Test"]);
        temp.git(["config", "user.email", "rust-git-gui@example.invalid"]);
        let original = (1..=12)
            .map(|line| format!("line {line}\n"))
            .collect::<String>();
        fs::write(temp.path.join("tracked.txt"), &original).unwrap();
        temp.git(["add", "tracked.txt"]);
        temp.git(["commit", "-qm", "initial"]);

        let repository = Repository::open(&temp.path).unwrap();
        let changed = original
            .replace("line 2\n", "changed two\n")
            .replace("line 5\n", "line    5\n")
            .replace("line 10\n", "changed ten\n");
        fs::write(temp.path.join("tracked.txt"), &changed).unwrap();

        let separate_hunks = repository
            .diff_with_options(
                "tracked.txt",
                false,
                DiffOptions {
                    context_lines: 0,
                    ignore_whitespace: false,
                },
            )
            .unwrap();
        assert_eq!(
            separate_hunks
                .lines()
                .filter(|line| line.starts_with("@@ "))
                .count(),
            3
        );

        let ignore_space = repository
            .diff_with_options(
                "tracked.txt",
                false,
                DiffOptions {
                    context_lines: 0,
                    ignore_whitespace: true,
                },
            )
            .unwrap();
        assert_eq!(
            ignore_space
                .lines()
                .filter(|line| line.starts_with("@@ "))
                .count(),
            2
        );
        assert!(!ignore_space.contains("line    5"));
        assert!(repository.diff("tracked.txt", true).unwrap().is_empty());
        assert_eq!(
            fs::read_to_string(temp.path.join("tracked.txt")).unwrap(),
            changed
        );

        fs::write(temp.path.join("new.txt"), "new file\n").unwrap();
        let untracked = repository
            .untracked_diff_with_options(
                "new.txt",
                DiffOptions {
                    context_lines: 0,
                    ignore_whitespace: true,
                },
            )
            .unwrap();
        assert!(untracked.contains("+new file"));
        assert!(temp.path.join("new.txt").exists());
    }

    #[test]
    fn status_diff_stage_and_unstage_work_in_a_repository() {
        let temp = TempRepository::new();
        temp.git(["init", "-q"]);
        temp.git(["config", "user.name", "Rust Git GUI Test"]);
        temp.git(["config", "user.email", "rust-git-gui@example.invalid"]);
        fs::write(temp.path.join("tracked file.txt"), "before\n").unwrap();
        temp.git(["add", "tracked file.txt"]);
        temp.git(["commit", "-qm", "initial"]);

        fs::write(temp.path.join("tracked file.txt"), "after\n").unwrap();
        let repository = Repository::open(&temp.path).unwrap();
        assert!(!repository.head_label().unwrap().is_empty());
        let snapshot = repository.snapshot().unwrap();
        assert_eq!(snapshot.head, repository.head_label().unwrap());
        assert_eq!(snapshot.statuses.len(), 1);
        assert_eq!(snapshot.statuses[0].path, PathBuf::from("tracked file.txt"));
        assert_eq!(snapshot.statuses[0].index_status, ' ');
        assert_eq!(snapshot.statuses[0].worktree_status, 'M');
        assert!(!snapshot.statuses[0].is_staged());
        assert!(snapshot.statuses[0].is_unstaged());
        assert!(!snapshot.merge_in_progress);

        repository.stage("tracked file.txt").unwrap();
        let staged_snapshot = repository.snapshot().unwrap();
        assert_eq!(staged_snapshot.statuses[0].index_status, 'M');
        assert_eq!(staged_snapshot.statuses[0].worktree_status, ' ');
        assert!(staged_snapshot.statuses[0].is_staged());
        assert!(!staged_snapshot.statuses[0].is_unstaged());
        repository.unstage("tracked file.txt").unwrap();

        let status = repository.status().unwrap();
        assert_eq!(status.len(), 1);
        assert_eq!(status[0].worktree_status, 'M');
        assert!(
            repository
                .diff("tracked file.txt", false)
                .unwrap()
                .contains("+after")
        );

        repository.stage("tracked file.txt").unwrap();
        assert!(
            repository
                .diff("tracked file.txt", true)
                .unwrap()
                .contains("+after")
        );
        repository.unstage("tracked file.txt").unwrap();
        assert_eq!(repository.status().unwrap()[0].worktree_status, 'M');

        repository.stage("tracked file.txt").unwrap();
        assert!(repository.commit("update tracked file", false).is_ok());
        assert!(repository.status().unwrap().is_empty());

        temp.git(["checkout", "--detach", "-q", "HEAD"]);
        assert!(repository.head_label().unwrap().starts_with("HEAD ("));
        assert!(repository.snapshot().unwrap().head.starts_with("HEAD ("));

        fs::write(temp.path.join("new file.txt"), "new content\n").unwrap();
        let diff = repository.untracked_diff("new file.txt").unwrap();
        assert!(diff.contains("new file.txt"));
        assert!(diff.contains("+new content"));

        repository.stage_all().unwrap();
        assert!(repository.status().unwrap()[0].is_staged());
        repository.unstage("new file.txt").unwrap();
        assert_eq!(repository.status().unwrap()[0].index_status, '?');

        repository.stage_all().unwrap();
        repository.unstage_all().unwrap();
        let status = repository.status().unwrap();
        assert!(!status[0].is_staged());
        assert!(status[0].is_unstaged());

        assert!(repository.stage("../outside.txt").is_err());
    }

    #[test]
    fn reverts_unstaged_added_and_deleted_lines_without_changing_index() {
        let temp = TempRepository::new();
        temp.git(["init", "-q"]);
        temp.git(["config", "user.name", "Rust Git GUI Test"]);
        temp.git(["config", "user.email", "rust-git-gui@example.invalid"]);
        let original = "line 1\nline 2\nline 3\n";
        fs::write(temp.path.join("tracked file.txt"), original).unwrap();
        temp.git(["add", "tracked file.txt"]);
        temp.git(["commit", "-qm", "initial"]);

        let repository = Repository::open(&temp.path).unwrap();
        let changed = "first change\nline 2\nline 3\n";
        fs::write(temp.path.join("tracked file.txt"), changed).unwrap();

        repository
            .revert_diff_line("tracked file.txt", 1, "+first change")
            .unwrap();
        assert_eq!(
            fs::read_to_string(temp.path.join("tracked file.txt"))
                .unwrap()
                .replace("\r\n", "\n"),
            "line 2\nline 3\n"
        );
        assert!(
            repository
                .diff("tracked file.txt", true)
                .unwrap()
                .is_empty()
        );
        assert!(
            repository
                .diff("tracked file.txt", false)
                .unwrap()
                .contains("-line 1")
        );

        repository
            .revert_diff_line("tracked file.txt", 0, "-line 1")
            .unwrap();
        assert_eq!(
            fs::read_to_string(temp.path.join("tracked file.txt"))
                .unwrap()
                .replace("\r\n", "\n"),
            original
        );
        assert!(
            repository
                .diff("tracked file.txt", false)
                .unwrap()
                .is_empty()
        );
        assert!(
            repository
                .diff("tracked file.txt", true)
                .unwrap()
                .is_empty()
        );

        fs::write(temp.path.join("tracked file.txt"), changed).unwrap();
        assert!(
            repository
                .revert_diff_line("tracked file.txt", 1, "+stale selection")
                .is_err()
        );
        assert_eq!(
            fs::read_to_string(temp.path.join("tracked file.txt"))
                .unwrap()
                .replace("\r\n", "\n"),
            changed
        );
        fs::write(temp.path.join("untracked.txt"), "new file\n").unwrap();
        assert!(
            repository
                .revert_diff_line("untracked.txt", 0, "+new file")
                .is_err()
        );
        assert!(temp.path.join("untracked.txt").exists());
    }

    #[test]
    fn stages_and_unstages_single_added_and_deleted_lines() {
        let temp = TempRepository::new();
        temp.git(["init", "-q"]);
        temp.git(["config", "user.name", "Rust Git GUI Test"]);
        temp.git(["config", "user.email", "rust-git-gui@example.invalid"]);
        let original = "line 1\nline 2\nline 3\n";
        fs::write(temp.path.join("tracked file.txt"), original).unwrap();
        temp.git(["add", "tracked file.txt"]);
        temp.git(["commit", "-qm", "initial"]);

        let repository = Repository::open(&temp.path).unwrap();
        let changed = "first change\nline 2\nline 3\n";
        fs::write(temp.path.join("tracked file.txt"), changed).unwrap();

        assert!(
            repository
                .apply_diff_line("tracked file.txt", 1, "+line 2", false)
                .is_err()
        );
        assert!(
            repository
                .diff("tracked file.txt", true)
                .unwrap()
                .is_empty()
        );
        repository
            .apply_diff_line("tracked file.txt", 1, "+first change", false)
            .unwrap();
        let staged = repository.diff("tracked file.txt", true).unwrap();
        assert!(staged.contains("+first change"));
        assert!(!staged.contains("-line 1"));
        assert_eq!(
            fs::read_to_string(temp.path.join("tracked file.txt")).unwrap(),
            changed
        );

        repository
            .apply_diff_line("tracked file.txt", 0, "+first change", true)
            .unwrap();
        assert!(
            repository
                .diff("tracked file.txt", true)
                .unwrap()
                .is_empty()
        );

        repository
            .apply_diff_line("tracked file.txt", 0, "-line 1", false)
            .unwrap();
        let staged = repository.diff("tracked file.txt", true).unwrap();
        assert!(staged.contains("-line 1"));
        assert!(!staged.contains("+first change"));
        assert_eq!(
            fs::read_to_string(temp.path.join("tracked file.txt")).unwrap(),
            changed
        );

        repository
            .apply_diff_line("tracked file.txt", 0, "-line 1", true)
            .unwrap();
        assert!(
            repository
                .diff("tracked file.txt", true)
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            fs::read_to_string(temp.path.join("tracked file.txt")).unwrap(),
            changed
        );
    }

    #[test]
    fn stages_an_added_line_after_the_lines_it_replaces() {
        let temp = TempRepository::new();
        temp.git(["init", "-q"]);
        temp.git(["config", "user.name", "Rust Git GUI Test"]);
        temp.git(["config", "user.email", "rust-git-gui@example.invalid"]);
        fs::write(temp.path.join("file.txt"), "a\nb\nc\nd\n").unwrap();
        temp.git(["add", "file.txt"]);
        temp.git(["commit", "-qm", "initial"]);
        fs::write(temp.path.join("file.txt"), "a\nX\nY\nd\n").unwrap();
        let repository = Repository::open(&temp.path).unwrap();
        let index_text = || {
            let output = Command::new("git")
                .args(["show", ":file.txt"])
                .current_dir(&temp.path)
                .output()
                .unwrap();
            String::from_utf8(output.stdout).unwrap()
        };

        repository
            .apply_diff_line("file.txt", 3, "+Y", false)
            .unwrap();
        assert_eq!(index_text(), "a\nb\nc\nY\nd\n");

        repository
            .apply_diff_line("file.txt", 2, "+X", false)
            .unwrap();
        assert_eq!(index_text(), "a\nb\nc\nX\nY\nd\n");
        repository
            .apply_diff_line("file.txt", 0, "-b", false)
            .unwrap();
        repository
            .apply_diff_line("file.txt", 0, "-c", false)
            .unwrap();
        assert_eq!(index_text(), "a\nX\nY\nd\n");
    }

    #[test]
    fn stages_the_deleted_duplicate_line_that_was_selected() {
        let temp = TempRepository::new();
        temp.git(["init", "-q"]);
        temp.git(["config", "user.name", "Rust Git GUI Test"]);
        temp.git(["config", "user.email", "rust-git-gui@example.invalid"]);
        temp.git(["config", "core.autocrlf", "false"]);
        let original = "k1\nk2\ndup\nk3\nk4\nk5\ndup\nend\n";
        fs::write(temp.path.join("file.txt"), original).unwrap();
        temp.git(["add", "file.txt"]);
        temp.git(["commit", "-qm", "initial"]);
        let changed = "n1\nn2\nn3\nn4\nk1\nk2\nk3\nk4\nk5\ndup\nend\n";
        fs::write(temp.path.join("file.txt"), changed).unwrap();
        let repository = Repository::open(&temp.path).unwrap();
        let index_text = || {
            let output = Command::new("git")
                .args(["show", ":file.txt"])
                .current_dir(&temp.path)
                .output()
                .unwrap();
            String::from_utf8(output.stdout).unwrap()
        };

        repository
            .apply_diff_line("file.txt", 4, "-dup", false)
            .unwrap();
        assert_eq!(index_text(), "k1\nk2\nk3\nk4\nk5\ndup\nend\n");

        repository
            .apply_diff_line("file.txt", 0, "-dup", true)
            .unwrap();
        assert_eq!(index_text(), original);

        repository.revert_diff_line("file.txt", 4, "-dup").unwrap();
        assert_eq!(
            fs::read_to_string(temp.path.join("file.txt")).unwrap(),
            "n1\nn2\nn3\nn4\nk1\nk2\ndup\nk3\nk4\nk5\ndup\nend\n"
        );
    }

    #[test]
    fn stages_and_unstages_a_single_diff_hunk() {
        let temp = TempRepository::new();
        temp.git(["init", "-q"]);
        temp.git(["config", "user.name", "Rust Git GUI Test"]);
        temp.git(["config", "user.email", "rust-git-gui@example.invalid"]);
        let original = (1..=15)
            .map(|line| format!("line {line}\n"))
            .collect::<String>();
        fs::write(temp.path.join("tracked file.txt"), &original).unwrap();
        temp.git(["add", "tracked file.txt"]);
        temp.git(["commit", "-qm", "initial"]);

        let repository = Repository::open(&temp.path).unwrap();
        let changed = original
            .replace("line 1\n", "first change\n")
            .replace("line 15\n", "last change\n");
        fs::write(temp.path.join("tracked file.txt"), &changed).unwrap();

        repository
            .apply_diff_hunk("tracked file.txt", 0, false)
            .unwrap();
        let staged = repository.diff("tracked file.txt", true).unwrap();
        let unstaged = repository.diff("tracked file.txt", false).unwrap();
        assert!(staged.contains("+first change"));
        assert!(!staged.contains("+last change"));
        assert!(!unstaged.contains("+first change"));
        assert!(unstaged.contains("+last change"));
        assert_eq!(
            fs::read_to_string(temp.path.join("tracked file.txt")).unwrap(),
            changed
        );

        repository
            .apply_diff_hunk("tracked file.txt", 0, true)
            .unwrap();
        assert!(
            repository
                .diff("tracked file.txt", true)
                .unwrap()
                .is_empty()
        );
        let unstaged = repository.diff("tracked file.txt", false).unwrap();
        assert!(unstaged.contains("+first change"));
        assert!(unstaged.contains("+last change"));
        assert_eq!(
            fs::read_to_string(temp.path.join("tracked file.txt")).unwrap(),
            changed
        );

        fs::write(temp.path.join("untracked.txt"), "new file\n").unwrap();
        assert!(
            repository
                .apply_diff_hunk("untracked.txt", 0, false)
                .is_err()
        );
        assert!(temp.path.join("untracked.txt").exists());
    }

    #[test]
    fn discards_only_worktree_changes_and_removes_untracked_files() {
        let temp = TempRepository::new();
        temp.git(["init", "-q"]);
        temp.git(["config", "user.name", "Rust Git GUI Test"]);
        temp.git(["config", "user.email", "rust-git-gui@example.invalid"]);
        fs::write(temp.path.join("tracked.txt"), "base\n").unwrap();
        temp.git(["add", "tracked.txt"]);
        temp.git(["commit", "-qm", "initial"]);

        fs::write(temp.path.join("tracked.txt"), "staged version\n").unwrap();
        temp.git(["add", "tracked.txt"]);
        fs::write(temp.path.join("tracked.txt"), "unstaged version\n").unwrap();
        fs::write(temp.path.join("new file.txt"), "untracked\n").unwrap();

        let repository = Repository::open(&temp.path).unwrap();
        repository.discard_worktree("tracked.txt").unwrap();
        assert_eq!(
            fs::read_to_string(temp.path.join("tracked.txt"))
                .unwrap()
                .replace("\r\n", "\n"),
            "staged version\n"
        );
        assert!(
            repository
                .diff("tracked.txt", true)
                .unwrap()
                .contains("+staged version")
        );
        assert!(repository.diff("tracked.txt", false).unwrap().is_empty());

        repository.discard_worktree("new file.txt").unwrap();
        assert!(!temp.path.join("new file.txt").exists());
        assert_eq!(repository.status().unwrap().len(), 1);
    }

    #[test]
    fn amend_replaces_the_current_commit() {
        let temp = TempRepository::new();
        temp.git(["init", "-q"]);
        temp.git(["config", "user.name", "Rust Git GUI Test"]);
        temp.git(["config", "user.email", "rust-git-gui@example.invalid"]);
        fs::write(temp.path.join("tracked.txt"), "before\n").unwrap();
        temp.git(["add", "tracked.txt"]);
        temp.git(["commit", "-qm", "initial"]);

        let repository = Repository::open(&temp.path).unwrap();
        assert_eq!(repository.last_commit_message().unwrap(), "initial");
        fs::write(temp.path.join("tracked.txt"), "second\n").unwrap();
        temp.git(["add", "tracked.txt"]);
        repository.commit("second commit", false).unwrap();

        fs::write(temp.path.join("tracked.txt"), "after\n").unwrap();
        temp.git(["add", "tracked.txt"]);
        repository
            .commit("amended subject\n\nbody with trailing space \r\n", true)
            .unwrap();

        let count = Command::new("git")
            .args(["rev-list", "--count", "HEAD"])
            .current_dir(&temp.path)
            .output()
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&count.stdout).trim(), "2");

        let subject = Command::new("git")
            .args(["log", "-1", "--format=%s"])
            .current_dir(&temp.path)
            .output()
            .unwrap();
        assert_eq!(
            String::from_utf8_lossy(&subject.stdout).trim(),
            "amended subject"
        );
        let amended_object = Command::new("git")
            .args(["cat-file", "commit", "HEAD"])
            .current_dir(&temp.path)
            .output()
            .unwrap();
        let amended_object = String::from_utf8_lossy(&amended_object.stdout);
        assert!(amended_object.contains("body with trailing space"));
        assert!(!amended_object.contains('\r'));
        let commits = repository.recent_commits(20).unwrap();
        assert_eq!(commits.len(), 2);
        assert_eq!(commits[0].subject, "amended subject");
        assert_eq!(commits[1].subject, "initial");
        assert_eq!(commits[0].author, "Rust Git GUI Test");
        assert_eq!(commits[0].date.len(), 10);
        assert!(
            repository
                .commit_diff(&commits[0].hash)
                .unwrap()
                .contains("+after")
        );
        assert!(repository.commit_diff("not-a-hash").is_err());
        assert!(repository.status().unwrap().is_empty());
    }

    #[test]
    fn switches_local_branches_and_preserves_conflicting_worktree_edits() {
        let temp = TempRepository::new();
        temp.git(["init", "-q"]);
        temp.git(["config", "user.name", "Rust Git GUI Test"]);
        temp.git(["config", "user.email", "rust-git-gui@example.invalid"]);
        fs::write(temp.path.join("tracked.txt"), "base\n").unwrap();
        temp.git(["add", "tracked.txt"]);
        temp.git(["commit", "-qm", "initial"]);

        let repository = Repository::open(&temp.path).unwrap();
        let original_branch = repository.head_label().unwrap();
        temp.git(["branch", "feature/test"]);
        assert!(
            repository
                .branches()
                .unwrap()
                .contains(&"feature/test".to_owned())
        );

        repository.switch_branch("feature/test").unwrap();
        fs::write(temp.path.join("tracked.txt"), "feature\n").unwrap();
        temp.git(["add", "tracked.txt"]);
        temp.git(["commit", "-qm", "feature change"]);
        repository.switch_branch(&original_branch).unwrap();

        assert!(repository.delete_branch("feature/test").is_err());
        temp.git(["branch", "feature/merged"]);
        repository.delete_branch("feature/merged").unwrap();
        assert!(repository.delete_branch(&original_branch).is_err());

        fs::write(temp.path.join("tracked.txt"), "local edit\n").unwrap();
        assert!(repository.switch_branch("feature/test").is_err());
        assert_eq!(repository.head_label().unwrap(), original_branch);
        assert_eq!(
            fs::read_to_string(temp.path.join("tracked.txt")).unwrap(),
            "local edit\n"
        );
    }

    #[test]
    fn aborts_a_conflicted_merge_and_restores_current_branch_content() {
        let temp = TempRepository::new();
        temp.git(["init", "-q"]);
        temp.git(["config", "user.name", "Rust Git GUI Test"]);
        temp.git(["config", "user.email", "rust-git-gui@example.invalid"]);
        fs::write(temp.path.join("shared.txt"), "base\n").unwrap();
        temp.git(["add", "shared.txt"]);
        temp.git(["commit", "-qm", "initial"]);

        let repository = Repository::open(&temp.path).unwrap();
        let current_branch = repository.head_label().unwrap();
        temp.git(["switch", "-c", "feature/conflict"]);
        fs::write(temp.path.join("shared.txt"), "feature version\n").unwrap();
        temp.git(["add", "shared.txt"]);
        temp.git(["commit", "-qm", "feature update"]);
        temp.git(["switch", &current_branch]);
        fs::write(temp.path.join("shared.txt"), "main version\n").unwrap();
        temp.git(["add", "shared.txt"]);
        temp.git(["commit", "-qm", "main update"]);

        assert_eq!(
            repository.merge_branch("feature/conflict").unwrap(),
            MergeResult::Conflicts
        );
        let snapshot = repository.snapshot().unwrap();
        assert!(snapshot.merge_in_progress);
        assert!(
            snapshot
                .statuses
                .iter()
                .any(|status| { status.index_status == 'U' || status.worktree_status == 'U' })
        );

        repository.abort_merge().unwrap();
        assert!(!repository.merge_in_progress().unwrap());
        assert_eq!(repository.head_label().unwrap(), current_branch);
        assert_eq!(
            fs::read_to_string(temp.path.join("shared.txt"))
                .unwrap()
                .replace("\r\n", "\n"),
            "main version\n"
        );
        assert!(repository.status().unwrap().is_empty());
        assert!(repository.abort_merge().is_err());
    }

    #[test]
    fn merges_a_local_branch_without_conflicts() {
        let temp = TempRepository::new();
        temp.git(["init", "-q"]);
        temp.git(["config", "user.name", "Rust Git GUI Test"]);
        temp.git(["config", "user.email", "rust-git-gui@example.invalid"]);
        fs::write(temp.path.join("tracked.txt"), "base\n").unwrap();
        temp.git(["add", "tracked.txt"]);
        temp.git(["commit", "-qm", "initial"]);

        let repository = Repository::open(&temp.path).unwrap();
        let current_branch = repository.head_label().unwrap();
        temp.git(["switch", "-c", "feature/add-file"]);
        fs::write(temp.path.join("feature.txt"), "feature\n").unwrap();
        temp.git(["add", "feature.txt"]);
        temp.git(["commit", "-qm", "add feature file"]);
        temp.git(["switch", &current_branch]);

        assert_eq!(
            repository.merge_branch("feature/add-file").unwrap(),
            MergeResult::Merged
        );
        assert!(temp.path.join("feature.txt").exists());
        assert_eq!(repository.head_label().unwrap(), current_branch);
        assert!(repository.status().unwrap().is_empty());
        assert!(!repository.merge_in_progress().unwrap());
    }

    #[test]
    fn creates_and_switches_to_a_validated_branch() {
        let temp = TempRepository::new();
        temp.git(["init", "-q"]);
        temp.git(["config", "user.name", "Rust Git GUI Test"]);
        temp.git(["config", "user.email", "rust-git-gui@example.invalid"]);
        fs::write(temp.path.join("tracked.txt"), "contents\n").unwrap();
        temp.git(["add", "tracked.txt"]);
        temp.git(["commit", "-qm", "initial"]);

        let repository = Repository::open(&temp.path).unwrap();
        repository
            .create_and_switch_branch("feature/created")
            .unwrap();
        assert_eq!(repository.head_label().unwrap(), "feature/created");
        assert!(
            repository
                .branches()
                .unwrap()
                .contains(&"feature/created".to_owned())
        );
        assert!(repository.create_and_switch_branch("bad branch").is_err());
        assert!(
            repository
                .create_and_switch_branch("feature/created")
                .is_err()
        );
        assert_eq!(repository.head_label().unwrap(), "feature/created");
    }

    #[test]
    fn unstage_all_preserves_untracked_files_before_first_commit() {
        let temp = TempRepository::new();
        temp.git(["init", "-q"]);
        fs::write(temp.path.join("new file.txt"), "contents\n").unwrap();
        let repository = Repository::open(&temp.path).unwrap();
        assert_eq!(repository.last_commit_message().unwrap(), "");
        let snapshot = repository.snapshot().unwrap();
        assert!(!snapshot.merge_in_progress);
        assert_eq!(snapshot.statuses[0].index_status, '?');

        repository.stage_all().unwrap();
        assert!(repository.status().unwrap()[0].is_staged());
        repository.unstage_all().unwrap();

        let status = repository.status().unwrap();
        assert_eq!(status.len(), 1);
        assert_eq!(status[0].index_status, '?');
        assert!(temp.path.join("new file.txt").exists());
    }

    #[test]
    fn pushes_fetches_and_fast_forward_pulls_with_upstream_tracking() {
        let remote = TempRepository::new();
        remote.git(["init", "-q", "--bare"]);
        let remote_path = remote.path.to_string_lossy().into_owned();
        let first = TempRepository::new();
        first.git(["init", "-q"]);
        first.configure_identity();
        fs::write(first.path.join("one.txt"), "one\n").unwrap();
        first.git(["add", "one.txt"]);
        first.git(["commit", "-qm", "one"]);
        first.git(["remote", "add", "origin", remote_path.as_str()]);
        let repository = Repository::open(&first.path).unwrap();
        assert_eq!(repository.remotes().unwrap(), ["origin"]);
        assert!(repository.snapshot().unwrap().upstream.is_none());
        assert!(repository.fetch("missing", false).is_err());
        assert!(repository.push_current_branch("missing", true).is_err());

        let branch = repository.push_current_branch("origin", true).unwrap();
        let upstream = repository.snapshot().unwrap().upstream.unwrap();
        assert_eq!(upstream.name, format!("origin/{branch}"));
        assert_eq!(
            (upstream.ahead, upstream.behind, upstream.gone),
            (0, 0, false)
        );

        let second = TempRepository::new();
        second.git([
            "clone",
            "-q",
            "-b",
            branch.as_str(),
            remote_path.as_str(),
            ".",
        ]);
        second.configure_identity();
        fs::write(second.path.join("two.txt"), "two\n").unwrap();
        second.git(["add", "two.txt"]);
        second.git(["commit", "-qm", "two"]);
        second.git(["push", "-q"]);

        repository.fetch("origin", true).unwrap();
        assert_eq!(repository.snapshot().unwrap().upstream.unwrap().behind, 1);
        repository.pull_fast_forward().unwrap();
        assert_eq!(repository.snapshot().unwrap().upstream.unwrap().behind, 0);
        assert!(first.path.join("two.txt").exists());

        fs::write(first.path.join("local.txt"), "local\n").unwrap();
        first.git(["add", "local.txt"]);
        first.git(["commit", "-qm", "local"]);
        fs::write(second.path.join("three.txt"), "three\n").unwrap();
        second.git(["add", "three.txt"]);
        second.git(["commit", "-qm", "three"]);
        second.git(["push", "-q"]);
        repository.fetch("origin", false).unwrap();
        let upstream = repository.snapshot().unwrap().upstream.unwrap();
        assert_eq!((upstream.ahead, upstream.behind), (1, 1));
        assert!(repository.pull_fast_forward().is_err());
        assert!(!first.path.join("three.txt").exists());

        let (_, _, gone) =
            parse_status_v2(b"# branch.head main\0# branch.upstream origin/main\0").unwrap();
        assert!(gone.unwrap().gone);
    }

    #[test]
    fn resolves_content_and_delete_conflicts_and_detects_markers() {
        let temp = TempRepository::new();
        temp.git(["init", "-q"]);
        temp.configure_identity();
        fs::write(temp.path.join("shared.txt"), "base\n").unwrap();
        fs::write(temp.path.join("gone.txt"), "base\n").unwrap();
        temp.git(["add", "shared.txt", "gone.txt"]);
        temp.git(["commit", "-qm", "initial"]);
        let repository = Repository::open(&temp.path).unwrap();
        let current_branch = repository.head_label().unwrap();
        temp.git(["switch", "-q", "-c", "feature"]);
        fs::write(temp.path.join("shared.txt"), "feature version\n").unwrap();
        temp.git(["rm", "-q", "gone.txt"]);
        temp.git(["commit", "-qam", "feature update"]);
        temp.git(["switch", "-q", &current_branch]);
        fs::write(temp.path.join("shared.txt"), "main version\n").unwrap();
        fs::write(temp.path.join("gone.txt"), "main change\n").unwrap();
        temp.git(["commit", "-qam", "main update"]);

        assert_eq!(
            repository.merge_branch("feature").unwrap(),
            MergeResult::Conflicts
        );
        let snapshot = repository.snapshot().unwrap();
        assert_eq!(snapshot.statuses.len(), 2);
        assert!(
            snapshot
                .statuses
                .iter()
                .all(|status| status.is_unmerged() && status.is_unstaged() && !status.is_staged())
        );
        assert!(
            snapshot
                .merge_message
                .unwrap()
                .starts_with("Merge branch 'feature'")
        );
        assert!(repository.has_conflict_markers("shared.txt").unwrap());
        assert!(!repository.has_conflict_markers("gone.txt").unwrap());

        repository
            .resolve_conflict("shared.txt", ConflictSide::Theirs)
            .unwrap();
        assert_eq!(
            fs::read_to_string(temp.path.join("shared.txt"))
                .unwrap()
                .replace("\r\n", "\n"),
            "feature version\n"
        );
        repository
            .resolve_conflict("gone.txt", ConflictSide::Theirs)
            .unwrap();
        assert!(!temp.path.join("gone.txt").exists());
        assert!(
            repository
                .resolve_conflict("shared.txt", ConflictSide::Ours)
                .is_err()
        );
        let statuses = repository.snapshot().unwrap().statuses;
        assert!(
            statuses
                .iter()
                .all(|status| status.is_staged() && !status.is_unmerged())
        );

        repository.commit("Merge feature", false).unwrap();
        assert!(!repository.merge_in_progress().unwrap());
        assert!(repository.snapshot().unwrap().merge_message.is_none());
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
                .join(format!("git-gui-rust-core-{}-{unique}", std::process::id()));
            fs::create_dir(&path).unwrap();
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

        fn configure_identity(&self) {
            self.git(["config", "user.name", "Rust Git GUI Test"]);
            self.git(["config", "user.email", "rust-git-gui@example.invalid"]);
            self.git(["config", "commit.gpgsign", "false"]);
        }
    }

    impl Drop for TempRepository {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }
}
