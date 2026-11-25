use encoding_rs::{Encoding, UTF_8};
use std::collections::{HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};
#[cfg(not(windows))]
use std::process::Child;
use std::process::{Command, Output, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::thread;
use std::time::Instant;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

static TEMPORARY_FILE_SEQUENCE: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LastCommitMetadata {
    pub author: String,
    pub author_date: String,
    pub parent_count: usize,
}

/// Creates a command for a console program that opens no console window when the
/// caller is a Windows GUI-subsystem process.
pub fn background_command(program: impl AsRef<OsStr>) -> Command {
    let mut command = Command::new(program);
    #[cfg(test)]
    if command.get_program() == std::ffi::OsStr::new("git") {
        command
            .env("GIT_CONFIG_GLOBAL", test_git_config_path())
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_COUNT", "0")
            .env_remove("GIT_CONFIG");
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

#[cfg(test)]
fn test_git_config_path() -> &'static Path {
    static PATH: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    PATH.get_or_init(|| {
        let directory =
            std::env::temp_dir().join(format!("git-gui-rust-test-config-{}", std::process::id()));
        fs::create_dir_all(&directory).expect("could not create isolated Git config directory");
        directory.join("global.gitconfig")
    })
}

fn git_command() -> Command {
    background_command("git")
}

/// Runs `git config <args>` in `root`, or in the current directory when `root` is `None`.
///
/// Plain reads (`--get`, `--get-all` or `--get-regexp`, optionally with one scope,
/// `--null` or `--type=bool`) are answered from a cached `git config --list` snapshot,
/// like Git GUI's `load_config`, instead of starting one Git process per setting. The
/// output matches what Git would print. A snapshot is reloaded when any of its
/// configuration files changes. Every other invocation runs Git, and writes made
/// through this function discard the cached snapshots.
pub fn git_config_output(root: Option<&Path>, args: &[&str]) -> io::Result<Output> {
    if let Some(query) = config_cache::ConfigQuery::parse(args)
        && let Some(output) = config_cache::answer(root, &query)
    {
        return Ok(output);
    }
    let mut command = git_command();
    command.arg("config").args(args);
    if let Some(root) = root {
        command.current_dir(root);
    }
    let output = command.output();
    if !config_cache::is_read(args) {
        config_cache::invalidate();
    }
    output
}

mod config_cache {
    use super::git_command;
    use std::collections::HashMap;
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::process::{ExitStatus, Output};
    use std::sync::{Arc, Mutex, OnceLock, PoisonError};
    use std::time::SystemTime;

    enum Action<'a> {
        Get(&'a str),
        GetAll(&'a str),
        GetRegexp(&'a str),
    }

    pub(super) struct ConfigQuery<'a> {
        scope: Option<&'static str>,
        null: bool,
        boolean: bool,
        path: bool,
        action: Action<'a>,
    }

    impl<'a> ConfigQuery<'a> {
        pub(super) fn parse(args: &[&'a str]) -> Option<Self> {
            let mut scope = None;
            let mut null = false;
            let mut boolean = false;
            let mut path = false;
            let mut action = None;
            let mut args = args.iter();
            while let Some(&arg) = args.next() {
                match arg {
                    "--local" if scope.is_none() => scope = Some("local"),
                    "--global" if scope.is_none() => scope = Some("global"),
                    "--system" if scope.is_none() => scope = Some("system"),
                    "--null" | "-z" => null = true,
                    "--type=bool" | "--bool" => boolean = true,
                    "--type=path" | "--path" => path = true,
                    "--get" | "--get-all" | "--get-regexp" if action.is_none() => {
                        let name = *args.next()?;
                        action = Some(match arg {
                            "--get" => Action::Get(name),
                            "--get-all" => Action::GetAll(name),
                            _ => Action::GetRegexp(name),
                        });
                    }
                    _ => return None,
                }
            }
            let action = action?;
            if ((boolean || path) && matches!(action, Action::GetRegexp(_))) || (boolean && path) {
                return None;
            }
            Some(Self {
                scope,
                null,
                boolean,
                path,
                action,
            })
        }
    }

    pub(super) fn is_read(args: &[&str]) -> bool {
        args.iter().any(|arg| {
            matches!(
                *arg,
                "--get" | "--get-all" | "--get-regexp" | "--get-urlmatch" | "--list" | "-l"
            )
        })
    }

    struct Entry {
        scope: String,
        key: Vec<u8>,
        value: Option<Vec<u8>>,
    }

    type FileStamp = Option<(SystemTime, u64)>;

    struct Snapshot {
        entries: Vec<Entry>,
        files: Vec<(PathBuf, FileStamp)>,
    }

    impl Snapshot {
        fn is_current(&self) -> bool {
            self.files
                .iter()
                .all(|(path, stamp)| file_stamp(path) == *stamp)
        }
    }

    #[derive(Default)]
    struct Cache {
        generation: u64,
        snapshots: HashMap<(Option<PathBuf>, bool), Arc<Snapshot>>,
    }

    fn cache() -> &'static Mutex<Cache> {
        static CACHE: OnceLock<Mutex<Cache>> = OnceLock::new();
        CACHE.get_or_init(Default::default)
    }

    pub(super) fn invalidate() {
        let mut cache = cache().lock().unwrap_or_else(PoisonError::into_inner);
        cache.generation += 1;
        cache.snapshots.clear();
    }

    fn file_stamp(path: &Path) -> FileStamp {
        let metadata = fs::metadata(path).ok()?;
        Some((metadata.modified().ok()?, metadata.len()))
    }

    #[cfg(test)]
    fn global_config_candidates() -> Vec<PathBuf> {
        vec![super::test_git_config_path().to_path_buf()]
    }

    /// Global files that may appear later and must then invalidate a snapshot.
    #[cfg(not(test))]
    fn global_config_candidates() -> Vec<PathBuf> {
        if let Some(path) = std::env::var_os("GIT_CONFIG_GLOBAL") {
            return vec![PathBuf::from(path)];
        }
        let home = std::env::var_os("HOME")
            .filter(|home| !home.is_empty())
            .or_else(|| std::env::var_os("USERPROFILE"))
            .map(PathBuf::from);
        let xdg = std::env::var_os("XDG_CONFIG_HOME")
            .filter(|path| !path.is_empty())
            .map(PathBuf::from)
            .or_else(|| home.as_ref().map(|home| home.join(".config")));
        home.map(|home| home.join(".gitconfig"))
            .into_iter()
            .chain(xdg.map(|xdg| xdg.join("git").join("config")))
            .collect()
    }

    fn load(root: Option<&Path>, includes: bool) -> Option<Snapshot> {
        let mut command = git_command();
        command.args([
            "config",
            "--list",
            "--null",
            "--show-scope",
            "--show-origin",
        ]);
        if !includes {
            command.arg("--no-includes");
        }
        if let Some(root) = root {
            command.current_dir(root);
        }
        let output = command.output().ok()?;
        if !output.status.success() {
            return None;
        }
        let base = match root {
            Some(root) => root.to_path_buf(),
            None => std::env::current_dir().ok()?,
        };
        let mut files = global_config_candidates();
        let mut entries = Vec::new();
        let mut fields = output.stdout.split(|byte| *byte == 0);
        while let Some(scope) = fields.next().filter(|scope| !scope.is_empty()) {
            let origin = fields.next()?;
            let pair = fields.next()?;
            if let Some(path) = origin.strip_prefix(b"file:") {
                let path = base.join(std::str::from_utf8(path).ok()?);
                if !files.contains(&path) {
                    files.push(path);
                }
            }
            let (key, value) = match pair.iter().position(|byte| *byte == b'\n') {
                Some(index) => (pair[..index].to_vec(), Some(pair[index + 1..].to_vec())),
                None => (pair.to_vec(), None),
            };
            entries.push(Entry {
                scope: String::from_utf8_lossy(scope).into_owned(),
                key,
                value,
            });
        }
        let files = files
            .into_iter()
            .map(|path| {
                let stamp = file_stamp(&path);
                (path, stamp)
            })
            .collect();
        Some(Snapshot { entries, files })
    }

    fn snapshot(root: Option<&Path>, includes: bool) -> Option<Arc<Snapshot>> {
        let key = (root.map(Path::to_path_buf), includes);
        let generation = {
            let cache = cache().lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(snapshot) = cache.snapshots.get(&key)
                && snapshot.is_current()
            {
                return Some(Arc::clone(snapshot));
            }
            cache.generation
        };
        let snapshot = Arc::new(load(root, includes)?);
        let mut cache = cache().lock().unwrap_or_else(PoisonError::into_inner);
        // A write that finished while loading may not be reflected in this snapshot.
        if cache.generation == generation {
            cache.snapshots.insert(key, Arc::clone(&snapshot));
        }
        Some(snapshot)
    }

    pub(super) fn answer(root: Option<&Path>, query: &ConfigQuery) -> Option<Output> {
        // Scoped reads ignore include.path, as `git config --local` and friends do.
        let snapshot = snapshot(root, query.scope.is_none())?;
        if let Some(scope) = query.scope
            && !snapshot.entries.iter().any(|entry| entry.scope == scope)
            && scope == "local"
        {
            // Outside a repository Git reports an error rather than a missing key.
            return None;
        }
        let in_scope = |entry: &&Entry| query.scope.is_none_or(|scope| entry.scope == scope);
        let terminator = if query.null { b'\0' } else { b'\n' };
        let mut stdout = Vec::new();
        match query.action {
            Action::Get(key) | Action::GetAll(key) => {
                let key = canonical_key(key)?;
                let mut matches: Vec<&Entry> = snapshot
                    .entries
                    .iter()
                    .filter(in_scope)
                    .filter(|entry| entry.key == key)
                    .collect();
                if matches!(query.action, Action::Get(_)) && matches.len() > 1 {
                    matches.drain(..matches.len() - 1);
                }
                for entry in matches {
                    if query.boolean {
                        let value = parse_bool(entry.value.as_deref())?;
                        stdout.extend_from_slice(if value { b"true" } else { b"false" });
                    } else if query.path {
                        // Git expands `~` and `%(prefix)` paths and rejects missing values.
                        let value = entry.value.as_deref()?;
                        if matches!(value.first(), Some(b'~' | b'%' | b'/' | b'\\')) {
                            return None;
                        }
                        stdout.extend_from_slice(value);
                    } else {
                        stdout.extend_from_slice(entry.value.as_deref().unwrap_or_default());
                    }
                    stdout.push(terminator);
                }
            }
            Action::GetRegexp(pattern) => {
                let pattern = KeyPattern::parse(pattern)?;
                for entry in snapshot
                    .entries
                    .iter()
                    .filter(in_scope)
                    .filter(|entry| pattern.is_match(&entry.key))
                {
                    stdout.extend_from_slice(&entry.key);
                    if let Some(value) = &entry.value {
                        stdout.push(if query.null { b'\n' } else { b' ' });
                        stdout.extend_from_slice(value);
                    }
                    stdout.push(terminator);
                }
            }
        }
        let code = if stdout.is_empty() { 1 } else { 0 };
        Some(Output {
            status: exit_status(code),
            stdout,
            stderr: Vec::new(),
        })
    }

    /// Git's canonical key form: section and variable names are case-insensitive,
    /// subsection names are not. Unusual keys return `None` so Git reports them.
    fn canonical_key(key: &str) -> Option<Vec<u8>> {
        let bytes = key.as_bytes();
        let first = bytes.iter().position(|byte| *byte == b'.')?;
        let last = bytes.iter().rposition(|byte| *byte == b'.')?;
        let section = &bytes[..first];
        let name = &bytes[last + 1..];
        let valid_name_byte = |byte: &u8| byte.is_ascii_alphanumeric() || *byte == b'-';
        if section.is_empty()
            || !section.iter().all(valid_name_byte)
            || !name.first().is_some_and(u8::is_ascii_alphabetic)
            || !name.iter().all(valid_name_byte)
            || bytes[first..=last].contains(&b'\n')
        {
            return None;
        }
        let mut canonical = section.to_ascii_lowercase();
        canonical.extend_from_slice(&bytes[first..=last]);
        canonical.extend(name.iter().map(u8::to_ascii_lowercase));
        Some(canonical)
    }

    /// Git's boolean rules. Values Git would reject return `None` so Git reports them.
    fn parse_bool(value: Option<&[u8]>) -> Option<bool> {
        let Some(value) = value else {
            return Some(true);
        };
        let value = value.to_ascii_lowercase();
        match value.as_slice() {
            b"" | b"false" | b"no" | b"off" => Some(false),
            b"true" | b"yes" | b"on" => Some(true),
            _ => {
                let digits = value.strip_prefix(b"-").unwrap_or(&value);
                let digits = digits
                    .strip_suffix(b"k")
                    .or_else(|| digits.strip_suffix(b"m"))
                    .or_else(|| digits.strip_suffix(b"g"))
                    .unwrap_or(digits);
                if digits.is_empty() || !digits.iter().all(u8::is_ascii_digit) {
                    return None;
                }
                Some(digits.iter().any(|digit| *digit != b'0'))
            }
        }
    }

    #[derive(Clone, Copy)]
    struct PatternToken {
        byte: Option<u8>,
        repeat: bool,
    }

    /// The subset of POSIX extended regular expressions used for key lookups:
    /// literals, escapes, `.`, `*`, and `^`/`$` anchors.
    struct KeyPattern {
        tokens: Vec<PatternToken>,
        anchored_start: bool,
        anchored_end: bool,
    }

    impl KeyPattern {
        fn parse(pattern: &str) -> Option<Self> {
            // Git lowercases the regexp up to its first and after its last dot.
            let mut bytes = pattern.as_bytes().to_vec();
            let first = bytes.iter().position(|byte| *byte == b'.');
            let last = bytes.iter().rposition(|byte| *byte == b'.');
            let length = bytes.len();
            bytes[..first.unwrap_or(length)].make_ascii_lowercase();
            if let Some(last) = last {
                bytes[last + 1..].make_ascii_lowercase();
            }
            let mut body = bytes.as_slice();
            let anchored_start = body.first() == Some(&b'^');
            if anchored_start {
                body = &body[1..];
            }
            let anchored_end = body.last() == Some(&b'$') && !body.ends_with(b"\\$");
            if anchored_end {
                body = &body[..body.len() - 1];
            }
            let mut tokens: Vec<PatternToken> = Vec::new();
            let mut index = 0;
            while index < body.len() {
                let byte = body[index];
                index += 1;
                match byte {
                    b'\\' => {
                        let escaped = *body.get(index)?;
                        if escaped.is_ascii_alphanumeric() {
                            return None;
                        }
                        index += 1;
                        tokens.push(PatternToken {
                            byte: Some(escaped),
                            repeat: false,
                        });
                    }
                    b'.' => tokens.push(PatternToken {
                        byte: None,
                        repeat: false,
                    }),
                    b'*' => {
                        let token = tokens.last_mut().filter(|token| !token.repeat)?;
                        token.repeat = true;
                    }
                    b'^' | b'$' | b'[' | b']' | b'(' | b')' | b'{' | b'}' | b'|' | b'+' | b'?' => {
                        return None;
                    }
                    _ => tokens.push(PatternToken {
                        byte: Some(byte),
                        repeat: false,
                    }),
                }
            }
            Some(Self {
                tokens,
                anchored_start,
                anchored_end,
            })
        }

        fn is_match(&self, text: &[u8]) -> bool {
            if self.anchored_start {
                self.matches_here(&self.tokens, text)
            } else {
                (0..=text.len()).any(|start| self.matches_here(&self.tokens, &text[start..]))
            }
        }

        fn matches_here(&self, tokens: &[PatternToken], text: &[u8]) -> bool {
            let Some((token, rest)) = tokens.split_first() else {
                return !self.anchored_end || text.is_empty();
            };
            let accepts = |byte: u8| token.byte.is_none_or(|expected| expected == byte);
            if !token.repeat {
                return text.first().is_some_and(|byte| accepts(*byte))
                    && self.matches_here(rest, &text[1..]);
            }
            let mut length = 0;
            while length < text.len() && accepts(text[length]) {
                length += 1;
            }
            (0..=length)
                .rev()
                .any(|taken| self.matches_here(rest, &text[taken..]))
        }
    }

    fn exit_status(code: i32) -> ExitStatus {
        #[cfg(windows)]
        {
            use std::os::windows::process::ExitStatusExt;
            ExitStatus::from_raw(code as u32)
        }
        #[cfg(unix)]
        {
            use std::os::unix::process::ExitStatusExt;
            ExitStatus::from_raw(code << 8)
        }
    }
}

/// A Git command for network operations; there is no terminal to answer credential prompts.
fn network_git_command() -> Command {
    let mut command = git_command();
    command.env("GIT_TERMINAL_PROMPT", "0");
    command
}

#[derive(Clone, Debug, Default)]
pub struct CancellationToken(Arc<AtomicBool>);

impl CancellationToken {
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Relaxed);
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

#[cfg(not(windows))]
fn stop_process_tree(child: &mut Child) -> io::Result<()> {
    #[cfg(unix)]
    {
        unsafe extern "C" {
            fn kill(pid: i32, signal: i32) -> i32;
        }
        // The command starts its own process group so helpers are stopped with Git.
        if unsafe { kill(-(child.id() as i32), 9) } != 0 {
            let error = io::Error::last_os_error();
            if child.try_wait()?.is_none() {
                return Err(error);
            }
        }
    }
    #[cfg(not(unix))]
    child.kill()?;
    Ok(())
}

#[cfg(windows)]
mod process_job {
    use std::io;
    use std::mem::{size_of, zeroed};
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use std::process::Child;
    use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next,
    };
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
        SetInformationJobObject, TerminateJobObject,
    };
    use windows_sys::Win32::System::Threading::{OpenThread, ResumeThread, THREAD_SUSPEND_RESUME};

    pub(super) struct ProcessJob(OwnedHandle);

    impl ProcessJob {
        pub(super) fn new() -> io::Result<Self> {
            unsafe {
                let handle = CreateJobObjectW(std::ptr::null(), std::ptr::null());
                if handle.is_null() {
                    return Err(io::Error::last_os_error());
                }
                let job = Self(OwnedHandle::from_raw_handle(handle));
                let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = zeroed();
                limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
                if SetInformationJobObject(
                    job.0.as_raw_handle(),
                    JobObjectExtendedLimitInformation,
                    std::ptr::from_ref(&limits).cast(),
                    size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
                ) == 0
                {
                    return Err(io::Error::last_os_error());
                }
                Ok(job)
            }
        }

        pub(super) fn attach_and_resume(&self, child: &Child) -> io::Result<()> {
            unsafe {
                if AssignProcessToJobObject(self.0.as_raw_handle(), child.as_raw_handle()) == 0 {
                    return Err(io::Error::last_os_error());
                }
                // Git starts suspended, so it cannot launch helpers outside this job.
                let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0);
                if snapshot == INVALID_HANDLE_VALUE {
                    return Err(io::Error::last_os_error());
                }
                let snapshot = OwnedHandle::from_raw_handle(snapshot);
                let mut entry: THREADENTRY32 = zeroed();
                entry.dwSize = size_of::<THREADENTRY32>() as u32;
                let mut found = Thread32First(snapshot.as_raw_handle(), &mut entry);
                let mut resumed = false;
                while found != 0 {
                    if entry.th32OwnerProcessID == child.id() {
                        let thread = OpenThread(THREAD_SUSPEND_RESUME, 0, entry.th32ThreadID);
                        if thread.is_null() {
                            return Err(io::Error::last_os_error());
                        }
                        let thread = OwnedHandle::from_raw_handle(thread);
                        if ResumeThread(thread.as_raw_handle()) == u32::MAX {
                            return Err(io::Error::last_os_error());
                        }
                        resumed = true;
                    }
                    found = Thread32Next(snapshot.as_raw_handle(), &mut entry);
                }
                if resumed {
                    Ok(())
                } else {
                    Err(io::Error::other("could not find the suspended Git thread"))
                }
            }
        }

        pub(super) fn stop(&self) -> io::Result<()> {
            if unsafe { TerminateJobObject(self.0.as_raw_handle(), 1) } == 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        }
    }
}

fn cancellable_output(
    command: &mut Command,
    cancellation: &CancellationToken,
) -> io::Result<Output> {
    if cancellation.is_cancelled() {
        return Err(io::Error::new(
            io::ErrorKind::Interrupted,
            "Git operation cancelled before starting",
        ));
    }
    #[cfg(windows)]
    let job = {
        use std::os::windows::process::CommandExt;
        use windows_sys::Win32::System::Threading::{CREATE_NO_WINDOW, CREATE_SUSPENDED};
        command.creation_flags(CREATE_NO_WINDOW | CREATE_SUSPENDED);
        process_job::ProcessJob::new()?
    };
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    #[cfg(windows)]
    if let Err(error) = job.attach_and_resume(&child) {
        child.kill()?;
        child.wait()?;
        return Err(error);
    }
    let mut stdout = child.stdout.take().expect("piped stdout");
    let mut stderr = child.stderr.take().expect("piped stderr");
    let read_output = |reader: &mut dyn Read| {
        let mut bytes = Vec::new();
        reader.read_to_end(&mut bytes).map(|_| bytes)
    };
    thread::scope(|scope| {
        let stdout_reader = scope.spawn(|| read_output(&mut stdout));
        let stderr_reader = scope.spawn(|| read_output(&mut stderr));
        let mut cancelled = false;
        let mut stop_error = None;
        let mut status = None;
        let status = loop {
            if status.is_none() {
                status = child.try_wait()?;
            }
            if let Some(status) = status {
                if stdout_reader.is_finished() && stderr_reader.is_finished() {
                    break status;
                }
            }
            if !cancelled && cancellation.is_cancelled() {
                cancelled = true;
                #[cfg(windows)]
                {
                    stop_error = job.stop().err();
                }
                #[cfg(not(windows))]
                {
                    stop_error = stop_process_tree(&mut child).err();
                }
            }
            thread::sleep(Duration::from_millis(25));
        };
        let stdout = stdout_reader
            .join()
            .map_err(|_| io::Error::other("Git stdout reader stopped"))??;
        let stderr = stderr_reader
            .join()
            .map_err(|_| io::Error::other("Git stderr reader stopped"))??;
        // Keep the worker occupied until Git and its output readers have exited,
        // even if termination failed, so another mutation cannot race it.
        if let Some(error) = stop_error {
            return Err(error);
        }
        if cancelled {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "Git operation cancelled",
            ));
        }
        Ok(Output {
            status,
            stdout,
            stderr,
        })
    })
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FileStatus {
    pub path: PathBuf,
    pub index_status: char,
    pub worktree_status: char,
    pub is_submodule: bool,
}

pub fn file_status_description(status: &FileStatus, staged: bool) -> String {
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

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SpellCheckIssue {
    pub line: usize,
    pub word: String,
    pub character_offset: usize,
    pub suggestions: Vec<String>,
}

pub fn replace_spelling_issue(
    message: &str,
    issue: &SpellCheckIssue,
    replacement: &str,
) -> io::Result<String> {
    let mut lines: Vec<String> = message.split_inclusive('\n').map(str::to_owned).collect();
    let line = lines.get_mut(issue.line.saturating_sub(1)).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "spelling result refers to a missing line",
        )
    })?;
    let content_end = line.trim_end_matches(['\n', '\r']).len();
    let content = &line[..content_end];
    let start = content
        .char_indices()
        .nth(issue.character_offset.saturating_sub(1))
        .map(|(index, _)| index)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "spelling result is stale"))?;
    let end = content
        .char_indices()
        .nth(issue.character_offset.saturating_sub(1) + issue.word.chars().count())
        .map(|(index, _)| index)
        .unwrap_or(content_end);
    if start >= end || &content[start..end] != issue.word {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "spelling result is stale",
        ));
    }
    line.replace_range(start..end, replacement);
    Ok(lines.concat())
}

pub fn append_signoff(message: &str, identity: &str) -> String {
    let signoff = format!("Signed-off-by: {identity}");
    let body = message.trim_end_matches(['\r', '\n']);
    if body.lines().last() == Some(signoff.as_str()) {
        return message.to_owned();
    }

    let mut updated = body.to_owned();
    if !body.is_empty() {
        updated.push('\n');
        let last_line = body.rsplit('\n').next().unwrap_or_default();
        if !is_message_header(last_line) {
            updated.push('\n');
        }
    }
    updated.push_str(&signoff);
    updated
}

fn is_message_header(line: &str) -> bool {
    let Some((name, _)) = line.split_once(':') else {
        return false;
    };
    let Some((prefix, suffix)) = name.split_once('-') else {
        return false;
    };
    !prefix.is_empty()
        && prefix
            .chars()
            .next()
            .is_some_and(|character| character.is_ascii_uppercase())
        && prefix
            .chars()
            .all(|character| character.is_ascii_alphabetic())
        && !suffix.is_empty()
        && suffix
            .chars()
            .all(|character| character.is_ascii_alphabetic() || character == '-')
}

#[derive(Debug, Eq, PartialEq)]
pub struct CommitSummary {
    pub hash: String,
    pub short_hash: String,
    pub subject: String,
    pub author: String,
    pub date: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TreeFile {
    pub path: PathBuf,
    pub repository_path: PathBuf,
    pub object_id: String,
    pub commit_id: String,
    pub is_submodule: bool,
    pub repository_root: PathBuf,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WorkingTreeFile {
    pub path: PathBuf,
    pub repository_path: PathBuf,
    pub repository_root: PathBuf,
    pub is_submodule: bool,
}

struct UnmergedStage {
    mode: String,
    object_id: String,
    stage: u8,
}

#[derive(Clone, Debug)]
pub struct RevertUndo {
    repository: PathBuf,
    path: PathBuf,
    patches: Vec<String>,
    after: RevertFileState,
}

struct TemporaryFile {
    path: PathBuf,
}

impl TemporaryFile {
    fn new(path: PathBuf) -> Self {
        Self { path }
    }
}

impl Drop for TemporaryFile {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

impl RevertUndo {
    pub fn path(&self) -> &Path {
        &self.path
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum RevertFileState {
    Missing,
    File(Vec<u8>, std::fs::Permissions),
    Symlink(PathBuf),
}

impl RevertFileState {
    fn read(path: &Path) -> io::Result<Self> {
        let metadata = match std::fs::symlink_metadata(path) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Self::Missing),
            Err(error) => return Err(error),
        };
        if metadata.file_type().is_symlink() {
            std::fs::read_link(path).map(Self::Symlink)
        } else if metadata.is_file() {
            Ok(Self::File(std::fs::read(path)?, metadata.permissions()))
        } else {
            Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "revert undo supports files and symbolic links only",
            ))
        }
    }

    fn restore(&self, path: &Path) -> io::Result<()> {
        match std::fs::symlink_metadata(path) {
            Ok(metadata) if metadata.is_dir() => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "cannot restore a directory as a reverted file",
                ));
            }
            Ok(_) => std::fs::remove_file(path)?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        match self {
            Self::Missing => Ok(()),
            Self::File(contents, permissions) => {
                std::fs::write(path, contents)?;
                std::fs::set_permissions(path, permissions.clone())
            }
            #[cfg(unix)]
            Self::Symlink(target) => std::os::unix::fs::symlink(target, path),
            #[cfg(windows)]
            Self::Symlink(target) => std::os::windows::fs::symlink_file(target, path),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BlameLine {
    pub commit_id: String,
    pub author: String,
    pub summary: String,
    pub original_line_number: usize,
    pub original_path: PathBuf,
    pub previous: Option<BlameParent>,
    pub line_number: usize,
    pub text: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BlameParent {
    pub commit_id: String,
    pub path: PathBuf,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ParentBlame {
    pub commit_id: String,
    pub path: PathBuf,
    pub line_number: usize,
    pub lines: Vec<BlameLine>,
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

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GuiTool {
    pub name: String,
    pub command: String,
    pub title: Option<String>,
    pub prompt: Option<String>,
    pub confirm: bool,
    pub needs_file: bool,
    pub no_console: bool,
    pub no_rescan: bool,
    pub arg_prompt: Option<String>,
    pub rev_prompt: Option<String>,
    pub rev_unmerged: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GuiToolConfigScope {
    pub name: String,
    pub local: bool,
    pub global: bool,
    pub system: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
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
    pub whole_file: bool,
    pub ignore_whitespace: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GuiBehaviorOptions {
    pub prune_during_fetch: bool,
    pub match_tracking_branch: bool,
    pub restore_tabs: bool,
    pub trust_modification_time: bool,
    pub warn_detached_commit: bool,
    pub diff_context_lines: u8,
    pub diff_whole_file: bool,
    pub show_untracked: bool,
    pub autosize_file_lists: bool,
    pub textconv: bool,
    pub user_name: String,
    pub user_email: String,
    pub merge_tool: String,
    pub diff_opts: String,
    pub browser_command: String,
    pub new_branch_template: String,
    pub spelling_dictionary: String,
    pub commit_message_width: u8,
    pub merge_summary: bool,
    pub merge_verbosity: u8,
    pub merge_diffstat: bool,
}

/// A Tk-style font from `gui.fontui` or `gui.fontdiff`.
/// Positive sizes are points and negative sizes are pixels, as in Tk.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GuiFont {
    pub family: String,
    pub size: i16,
    pub bold: bool,
    pub italic: bool,
}

impl GuiFont {
    pub fn ui_default() -> Self {
        Self {
            family: "Segoe UI".to_owned(),
            size: 9,
            bold: false,
            italic: false,
        }
    }

    pub fn diff_default() -> Self {
        Self {
            family: "Consolas".to_owned(),
            size: 10,
            bold: false,
            italic: false,
        }
    }

    pub fn parse(specification: &str, fallback: Self) -> io::Result<Self> {
        if specification.trim().is_empty() {
            return Ok(fallback);
        }
        let invalid = |message: String| io::Error::new(io::ErrorKind::InvalidData, message);
        let mut font = fallback;
        let mut arguments = parse_tcl_words(specification)
            .map_err(|error| invalid(format!("invalid font specification: {error}")))?
            .into_iter();
        while let Some(option) = arguments.next() {
            let mut value = || {
                arguments
                    .next()
                    .ok_or_else(|| invalid(format!("font option {option} is missing a value")))
            };
            match option.as_str() {
                "-family" => font.family = value()?,
                "-size" => {
                    let raw = value()?;
                    font.size = raw
                        .parse::<i16>()
                        .map_err(|error| invalid(format!("invalid font size '{raw}': {error}")))?;
                }
                "-weight" => font.bold = value()?.eq_ignore_ascii_case("bold"),
                "-slant" => font.italic = value()?.eq_ignore_ascii_case("italic"),
                other if other.starts_with('-') => {
                    value()?;
                }
                other => return Err(invalid(format!("unexpected font argument '{other}'"))),
            }
        }
        font.validate()?;
        Ok(font)
    }

    pub fn validate(&self) -> io::Result<()> {
        if self.family.trim().is_empty() || !(6..=72).contains(&self.size.unsigned_abs()) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "font family must be non-empty and size must be between 6 and 72",
            ));
        }
        Ok(())
    }

    pub fn git_config_value(&self) -> String {
        format!(
            "-family \"{}\" -size {} -weight {} -slant {} -underline 0 -overstrike 0",
            self.family.replace('\\', r"\\").replace('"', r#"\""#),
            self.size,
            if self.bold { "bold" } else { "normal" },
            if self.italic { "italic" } else { "roman" },
        )
    }
}

fn parse_tcl_words(value: &str) -> io::Result<Vec<String>> {
    let mut words = Vec::new();
    let mut current = String::new();
    let mut quote = false;
    let mut brace_depth = 0usize;
    let mut escaped = false;
    let mut active = false;
    for character in value.chars() {
        if escaped {
            current.push(character);
            escaped = false;
        } else if character == '\\' && brace_depth == 0 {
            escaped = true;
            active = true;
        } else if quote {
            if character == '"' {
                quote = false;
            } else {
                current.push(character);
            }
        } else if brace_depth > 0 {
            match character {
                '{' => brace_depth += 1,
                '}' => brace_depth -= 1,
                _ => {}
            }
            if brace_depth > 0 {
                current.push(character);
            }
        } else if character == '"' {
            quote = true;
            active = true;
        } else if character == '{' {
            brace_depth = 1;
            active = true;
        } else if character.is_whitespace() {
            if active {
                words.push(std::mem::take(&mut current));
                active = false;
            }
        } else {
            current.push(character);
            active = true;
        }
    }
    if escaped || quote || brace_depth > 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "incomplete quote, brace, or escape",
        ));
    }
    if active {
        words.push(current);
    }
    Ok(words)
}

impl Default for DiffOptions {
    fn default() -> Self {
        Self {
            context_lines: 3,
            whole_file: false,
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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CloneMode {
    #[default]
    Standard,
    FullCopy,
    Shared,
}

#[derive(Clone)]
pub struct Repository {
    root: PathBuf,
    git_dir: PathBuf,
    common_dir: PathBuf,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct GuiWindowGeometry {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct GuiPaneGeometry {
    pub file_column: i32,
    pub staged_height: i32,
}

impl Repository {
    pub fn gui_window_geometry(&self) -> io::Result<Option<GuiWindowGeometry>> {
        let output = git_config_output(Some(&self.root), &["--local", "--get", "gui.geometry"])?;
        if output.status.code() == Some(1) {
            return Ok(None);
        }
        let output = checked_output(output, "read gui.geometry")?;
        let value = String::from_utf8_lossy(&output.stdout);
        let first = value
            .split_whitespace()
            .next()
            .unwrap_or_default()
            .trim_matches(['{', '}']);
        Ok(Some(Self::parse_gui_window_geometry(first)?))
    }

    pub fn gui_pane_geometry(&self) -> io::Result<Option<GuiPaneGeometry>> {
        let output = git_config_output(Some(&self.root), &["--local", "--get", "gui.geometry"])?;
        if output.status.code() == Some(1) {
            return Ok(None);
        }
        let output = checked_output(output, "read gui.geometry panes")?;
        let value = String::from_utf8_lossy(&output.stdout);
        let mut values = value.split_whitespace();
        let _ = values.next();
        let Some(file_column) = values.next().and_then(|value| value.parse().ok()) else {
            return Ok(None);
        };
        let Some(staged_height) = values.next().and_then(|value| value.parse().ok()) else {
            return Ok(None);
        };
        Ok(Some(GuiPaneGeometry {
            file_column,
            staged_height,
        }))
    }

    fn parse_gui_window_geometry(value: &str) -> io::Result<GuiWindowGeometry> {
        let (dimensions, _) = value
            .split_once(|character: char| matches!(character, '+' | '-'))
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "invalid gui.geometry"))?;
        let (width, height) = dimensions.split_once('x').ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                "invalid gui.geometry dimensions",
            )
        })?;
        let position = &value[dimensions.len()..];
        let y_start = position[1..]
            .find(|character: char| matches!(character, '+' | '-'))
            .map(|index| index + 1)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "invalid gui.geometry y"))?;
        let x = position[..y_start]
            .trim_start_matches('+')
            .parse::<i32>()
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "invalid gui.geometry x"))?;
        let y = position[y_start..]
            .trim_start_matches('+')
            .parse::<i32>()
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "invalid gui.geometry y"))?;
        let width = width.parse::<i32>().map_err(|_| {
            io::Error::new(io::ErrorKind::InvalidData, "invalid gui.geometry width")
        })?;
        let height = height.parse::<i32>().map_err(|_| {
            io::Error::new(io::ErrorKind::InvalidData, "invalid gui.geometry height")
        })?;
        if width <= 0 || height <= 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "invalid gui.geometry",
            ));
        }
        Ok(GuiWindowGeometry {
            x,
            y,
            width,
            height,
        })
    }

    pub fn gui_window_maximized(&self) -> io::Result<bool> {
        let output = git_config_output(Some(&self.root), &["--local", "--get", "gui.wmstate"])?;
        if output.status.code() == Some(1) {
            return Ok(false);
        }
        let output = checked_output(output, "read gui.wmstate")?;
        Ok(String::from_utf8_lossy(&output.stdout).trim() == "zoomed")
    }

    pub fn save_gui_window_state(
        &self,
        geometry: GuiWindowGeometry,
        maximized: bool,
        panes: Option<GuiPaneGeometry>,
    ) -> io::Result<()> {
        if geometry.width <= 0 || geometry.height <= 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "window geometry must have positive dimensions",
            ));
        }
        for (key, value) in [
            (
                "gui.geometry",
                format!(
                    "{}x{}{}{}{}",
                    geometry.width,
                    geometry.height,
                    if geometry.x >= 0 { "+" } else { "" },
                    geometry.x,
                    format!("{}{}", if geometry.y >= 0 { "+" } else { "" }, geometry.y)
                ) + &panes.map_or_else(String::new, |panes| {
                    format!(" {} {}", panes.file_column, panes.staged_height)
                }),
            ),
            (
                "gui.wmstate",
                if maximized { "zoomed" } else { "normal" }.to_owned(),
            ),
        ] {
            checked_output(
                git_config_output(Some(&self.root), &["--local", "--replace-all", key, &value])?,
                "save Git GUI window state",
            )?;
        }
        Ok(())
    }

    pub fn load_commit_draft_backup(&self) -> io::Result<Option<String>> {
        let message = self.git_dir.join("GITGUI_MSG");
        let backup = self.git_dir.join("GITGUI_BCK");
        let mut candidates = [(message, false), (backup, true)];
        candidates.sort_by_key(|(path, _)| {
            fs::metadata(path)
                .and_then(|metadata| metadata.modified())
                .ok()
        });
        for (path, backup) in candidates.into_iter().rev() {
            match fs::read_to_string(&path) {
                Ok(contents) if !contents.trim().is_empty() => {
                    if backup {
                        let _ = fs::copy(&path, self.git_dir.join("GITGUI_MSG"));
                    }
                    return Ok(Some(contents));
                }
                Ok(_) => {}
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(error),
            }
        }
        Ok(None)
    }

    pub fn save_commit_draft_backup(&self, message: &str) -> io::Result<()> {
        let backup = self.git_dir.join("GITGUI_BCK");
        let message_path = self.git_dir.join("GITGUI_MSG");
        if message.trim().is_empty() {
            for path in [&backup, &message_path] {
                match fs::remove_file(path) {
                    Ok(()) => {}
                    Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                    Err(error) => return Err(error),
                }
            }
            return Ok(());
        }
        if message_path.exists() {
            fs::copy(&message_path, &backup)?;
        }
        fs::write(message_path, message)
    }

    pub fn gui_behavior_options(&self) -> io::Result<GuiBehaviorOptions> {
        Ok(GuiBehaviorOptions {
            prune_during_fetch: self.prune_during_fetch()?,
            match_tracking_branch: self.match_tracking_branch()?,
            restore_tabs: self.read_bool_config("gui.restoretabs", true)?,
            trust_modification_time: self.trust_modification_time()?,
            warn_detached_commit: self.warn_before_detached_commit()?,
            diff_context_lines: self.read_u8_config("gui.diffcontext", 3, 99)?,
            diff_whole_file: self.read_bool_config("gui.diffwholefile", false)?,
            show_untracked: self.read_bool_config("gui.displayuntracked", true)?,
            autosize_file_lists: self.autosize_file_lists()?,
            textconv: self.textconv_enabled()?,
            user_name: self.config_string("user.name")?.unwrap_or_default(),
            user_email: self.config_string("user.email")?.unwrap_or_default(),
            merge_tool: self.config_string("merge.guitool")?.unwrap_or_default(),
            diff_opts: self.config_string("gui.diffopts")?.unwrap_or_default(),
            browser_command: self.browser_command()?,
            new_branch_template: self.new_branch_template()?,
            spelling_dictionary: self
                .config_string("gui.spellingdictionary")?
                .unwrap_or_default(),
            commit_message_width: self.commit_message_width()?,
            merge_summary: self.read_bool_config("merge.summary", false)?,
            merge_verbosity: self.read_u8_config("merge.verbosity", 2, 5)?,
            merge_diffstat: self.read_bool_config("merge.diffstat", true)?,
        })
    }

    pub fn save_gui_behavior_options(&self, options: &GuiBehaviorOptions) -> io::Result<()> {
        self.save_gui_behavior_options_in_scope(options, "--local")
    }

    /// Saves the same settings in the user's global Git configuration.
    pub fn save_global_gui_behavior_options(&self, options: &GuiBehaviorOptions) -> io::Result<()> {
        self.save_gui_behavior_options_in_scope(options, "--global")
    }

    /// Reads only global values, using Git GUI's defaults for unset settings.
    pub fn global_gui_behavior_options(&self) -> io::Result<GuiBehaviorOptions> {
        Ok(GuiBehaviorOptions {
            prune_during_fetch: self.global_bool("gui.pruneduringfetch", false)?,
            match_tracking_branch: self.global_bool("gui.matchtrackingbranch", false)?,
            restore_tabs: self.global_bool("gui.restoretabs", true)?,
            trust_modification_time: self.global_bool("gui.trustmtime", false)?,
            warn_detached_commit: self.global_bool("gui.warndetachedcommit", true)?,
            diff_context_lines: self.global_u8("gui.diffcontext", 3, 99)?,
            diff_whole_file: self.global_bool("gui.diffwholefile", false)?,
            show_untracked: self.global_bool("gui.displayuntracked", true)?,
            autosize_file_lists: self.global_bool("gui.autosizefilelists", true)?,
            textconv: self.global_bool("gui.textconv", true)?,
            user_name: self.global_string("user.name")?.unwrap_or_default(),
            user_email: self.global_string("user.email")?.unwrap_or_default(),
            merge_tool: self.global_string("merge.guitool")?.unwrap_or_default(),
            diff_opts: self.global_string("gui.diffopts")?.unwrap_or_default(),
            browser_command: self.global_string("gui.browser")?.unwrap_or_default(),
            new_branch_template: self
                .global_string("gui.newbranchtemplate")?
                .unwrap_or_default(),
            spelling_dictionary: self
                .global_string("gui.spellingdictionary")?
                .unwrap_or_default(),
            commit_message_width: self.global_u8("gui.commitmsgwidth", 75, 99)?,
            merge_summary: self.global_bool("merge.summary", false)?,
            merge_verbosity: self.global_u8("merge.verbosity", 2, 5)?,
            merge_diffstat: self.global_bool("merge.diffstat", true)?,
        })
    }

    fn global_string(&self, key: &str) -> io::Result<Option<String>> {
        let output = git_config_output(Some(&self.root), &["--global", "--get", key])?;
        if output.status.code() == Some(1) {
            return Ok(None);
        }
        checked_output(output, &format!("read global {key}"))
            .map(|output| Some(String::from_utf8_lossy(&output.stdout).trim().to_owned()))
    }

    fn global_bool(&self, key: &str, default: bool) -> io::Result<bool> {
        match self.global_string(key)? {
            None => Ok(default),
            Some(value) => match value.to_ascii_lowercase().as_str() {
                "true" | "yes" | "on" | "1" => Ok(true),
                "false" | "no" | "off" | "0" => Ok(false),
                _ => Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("invalid global {key} boolean '{value}'"),
                )),
            },
        }
    }

    fn global_u8(&self, key: &str, default: u8, maximum: u8) -> io::Result<u8> {
        let Some(raw) = self.global_string(key)? else {
            return Ok(default);
        };
        let value = raw.parse::<u8>().map_err(|error| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("invalid global {key} value '{raw}': {error}"),
            )
        })?;
        if value > maximum {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("global {key} must be between 0 and {maximum}, got {value}"),
            ));
        }
        Ok(value)
    }

    /// Reads `gui.fontui` and `gui.fontdiff`; Git GUI keeps fonts in global config.
    pub fn gui_fonts(&self) -> io::Result<(GuiFont, GuiFont)> {
        let read = |key: &str, fallback: GuiFont| match self.global_string(key)? {
            Some(value) => GuiFont::parse(&value, fallback)
                .map_err(|error| io::Error::new(error.kind(), format!("{key}: {error}"))),
            None => Ok(fallback),
        };
        Ok((
            read("gui.fontui", GuiFont::ui_default())?,
            read("gui.fontdiff", GuiFont::diff_default())?,
        ))
    }

    pub fn save_gui_fonts(&self, ui: &GuiFont, diff: &GuiFont) -> io::Result<()> {
        ui.validate()?;
        diff.validate()?;
        for (key, font) in [("gui.fontui", ui), ("gui.fontdiff", diff)] {
            checked_output(
                git_command()
                    .args(["config", "--global", "--replace-all", key])
                    .arg(font.git_config_value())
                    .current_dir(&self.root)
                    .output()?,
                &format!("write global {key}"),
            )?;
        }
        Ok(())
    }

    fn save_gui_behavior_options_in_scope(
        &self,
        options: &GuiBehaviorOptions,
        scope: &str,
    ) -> io::Result<()> {
        if options.diff_context_lines > 99 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "gui.diffcontext must be between 0 and 99",
            ));
        }
        for (key, value) in [
            (
                "gui.pruneduringfetch",
                options.prune_during_fetch.to_string(),
            ),
            (
                "gui.matchtrackingbranch",
                options.match_tracking_branch.to_string(),
            ),
            ("gui.restoretabs", options.restore_tabs.to_string()),
            (
                "gui.trustmtime",
                options.trust_modification_time.to_string(),
            ),
            (
                "gui.warndetachedcommit",
                options.warn_detached_commit.to_string(),
            ),
            ("gui.diffcontext", options.diff_context_lines.to_string()),
            ("gui.diffwholefile", options.diff_whole_file.to_string()),
            ("gui.displayuntracked", options.show_untracked.to_string()),
            (
                "gui.autosizefilelists",
                options.autosize_file_lists.to_string(),
            ),
            ("gui.textconv", options.textconv.to_string()),
            ("merge.summary", options.merge_summary.to_string()),
            ("merge.diffstat", options.merge_diffstat.to_string()),
        ] {
            checked_output(
                git_config_output(Some(&self.root), &[scope, "--replace-all", key, &value])?,
                "write repository GUI behavior option",
            )?;
        }
        for (key, value) in [
            ("user.name", options.user_name.trim()),
            ("user.email", options.user_email.trim()),
            ("merge.guitool", options.merge_tool.trim()),
            ("gui.diffopts", options.diff_opts.trim()),
            ("gui.browser", options.browser_command.trim()),
            ("gui.newbranchtemplate", options.new_branch_template.trim()),
            ("gui.spellingdictionary", options.spelling_dictionary.trim()),
        ] {
            let mut command = git_command();
            command.args(["config", scope]);
            if value.is_empty() {
                command.args(["--unset-all", key]);
            } else {
                command.args(["--replace-all", key, value]);
            }
            let output = command.current_dir(&self.root).output()?;
            if !output.status.success() && output.status.code() != Some(5) {
                return Err(io::Error::other(format!(
                    "write repository GUI option '{key}': {}",
                    String::from_utf8_lossy(&output.stderr).trim()
                )));
            }
        }
        if !(1..=5).contains(&options.merge_verbosity) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "merge.verbosity must be between 1 and 5",
            ));
        }
        if options.commit_message_width > 99 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "gui.commitmsgwidth must be between 0 and 99",
            ));
        }
        for (key, value) in [
            ("merge.verbosity", options.merge_verbosity.to_string()),
            (
                "gui.commitmsgwidth",
                options.commit_message_width.to_string(),
            ),
        ] {
            checked_output(
                git_config_output(Some(&self.root), &[scope, "--replace-all", key, &value])?,
                &format!("write {key}"),
            )?;
        }
        Ok(())
    }

    fn config_string(&self, key: &str) -> io::Result<Option<String>> {
        let output = git_config_output(Some(&self.root), &["--local", "--get", key])?;
        if output.status.code() == Some(1) {
            return Ok(None);
        }
        checked_output(output, &format!("read local {key}"))
            .map(|output| Some(String::from_utf8_lossy(&output.stdout).trim().to_owned()))
    }

    pub fn diff_options(&self) -> io::Result<DiffOptions> {
        let options = self.gui_behavior_options()?;
        Ok(DiffOptions {
            context_lines: options.diff_context_lines,
            whole_file: options.diff_whole_file,
            ignore_whitespace: false,
        })
    }

    fn read_bool_config(&self, key: &str, default: bool) -> io::Result<bool> {
        let output = git_config_output(Some(&self.root), &["--type=bool", "--get", key])?;
        if output.status.code() == Some(1) {
            return Ok(default);
        }
        let output = checked_output(output, &format!("read {key}"))?;
        match output.stdout.as_slice() {
            b"true\n" => Ok(true),
            b"false\n" => Ok(false),
            _ => Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("Git returned an invalid {key} boolean"),
            )),
        }
    }

    fn read_u8_config(&self, key: &str, default: u8, maximum: u8) -> io::Result<u8> {
        let output = git_config_output(Some(&self.root), &["--get", key])?;
        if output.status.code() == Some(1) {
            return Ok(default);
        }
        let output = checked_output(output, &format!("read {key}"))?;
        let raw = String::from_utf8_lossy(&output.stdout);
        let value = raw.trim().parse::<u8>().map_err(|error| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("invalid {key} value '{}': {error}", raw.trim()),
            )
        })?;
        if value > maximum {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("{key} must be between 0 and {maximum}, got {value}"),
            ));
        }
        Ok(value)
    }

    pub fn rename_branch(&self, old_name: &str, new_name: &str) -> io::Result<()> {
        let old_name = old_name.trim();
        let new_name = new_name.trim();
        if old_name.is_empty() || new_name.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "branch name must not be empty",
            ));
        }
        self.require_local_branch_ref(old_name)?;
        if self.branches()?.iter().any(|branch| branch == new_name) {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                format!("local branch '{new_name}' already exists"),
            ));
        }
        checked_output(
            git_command()
                .args(["check-ref-format", "--branch", new_name])
                .current_dir(&self.root)
                .output()?,
            "validate branch name",
        )?;
        checked_output(
            git_command()
                .args(["branch", "-m", "--", old_name, new_name])
                .current_dir(&self.root)
                .output()?,
            "rename branch",
        )
        .map(|_| ())
    }

    pub fn count_objects(&self) -> io::Result<String> {
        checked_output(
            git_command()
                .args(["count-objects", "-v"])
                .current_dir(&self.root)
                .output()?,
            "read database statistics",
        )
        .map(|output| String::from_utf8_lossy(&output.stdout).into_owned())
    }

    pub fn compress_database(&self) -> io::Result<String> {
        for args in [
            &["pack-refs", "--prune"][..],
            &["reflog", "expire", "--all"][..],
            &["repack", "-a", "-d", "-l"][..],
            &["rerere", "gc"][..],
        ] {
            checked_output(
                git_command().args(args).current_dir(&self.root).output()?,
                "compress object database",
            )?;
        }
        Ok(self.count_objects()?)
    }

    pub fn verify_database(&self) -> io::Result<String> {
        checked_output(
            git_command()
                .args(["fsck", "--full", "--cache", "--strict"])
                .current_dir(&self.root)
                .output()?,
            "verify object database",
        )
        .map(|output| {
            let mut text = String::new();
            if !output.stdout.is_empty() {
                text.push_str(&String::from_utf8_lossy(&output.stdout));
            }
            if !output.stderr.is_empty() {
                if !text.is_empty() {
                    text.push('\n');
                }
                text.push_str(&String::from_utf8_lossy(&output.stderr));
            }
            if text.trim().is_empty() {
                "Object database verified successfully.".to_owned()
            } else {
                text
            }
        })
    }

    pub fn create(path: impl AsRef<Path>) -> io::Result<Self> {
        let path = path.as_ref();
        if !path.is_absolute() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "repository directory must be an absolute path",
            ));
        }
        if path.join(".git").try_exists()? {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "the directory already contains a Git repository",
            ));
        }
        let output = git_command().arg("init").arg("--").arg(path).output()?;
        checked_output(output, "create repository")?;
        Self::open(path)
    }

    pub fn clone_from(
        source: &str,
        path: impl AsRef<Path>,
        mode: CloneMode,
        recursive: bool,
        cancellation: &CancellationToken,
    ) -> io::Result<Self> {
        let path = path.as_ref();
        if source.trim().is_empty() || !path.is_absolute() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "clone requires a source and an absolute destination path",
            ));
        }
        let mut command = network_git_command();
        command.arg("clone");
        match mode {
            CloneMode::Standard => {}
            CloneMode::FullCopy => {
                command.args(["--no-hardlinks", "--no-local"]);
            }
            CloneMode::Shared => {
                if !Path::new(source).is_dir() {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "Shared clone requires a local repository directory",
                    ));
                }
                command.arg("--shared");
            }
        }
        if recursive {
            command.arg("--recurse-submodules");
        }
        command.arg("--").arg(source).arg(path);
        let output = cancellable_output(&mut command, cancellation)?;
        checked_output(output, "clone repository")?;
        Self::open(path)
    }

    pub fn open(path: impl AsRef<Path>) -> io::Result<Self> {
        let output = git_command()
            .args([
                "rev-parse",
                "--show-toplevel",
                "--absolute-git-dir",
                "--path-format=absolute",
                "--git-common-dir",
            ])
            .current_dir(path)
            .output()?;
        let output = checked_output(output, "locate repository")?;
        let path_output = String::from_utf8_lossy(&output.stdout);
        let paths: Vec<&str> = path_output.lines().collect();
        if paths.len() < 3 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Git did not return repository, git directory, and common directory paths",
            ));
        }
        let root = PathBuf::from(paths[0]);
        let git_dir = PathBuf::from(paths[1]);
        let common_dir = std::fs::canonicalize(paths[2])?;

        Ok(Self {
            root,
            git_dir,
            common_dir,
        })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn common_dir(&self) -> &Path {
        &self.common_dir
    }

    pub fn open_submodule(&self, path: impl AsRef<Path>) -> io::Result<Self> {
        let path = path.as_ref();
        validate_repo_relative(path)?;
        let root = self.root.join(path);
        if !root.join(".git").try_exists()? {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                format!(
                    "Submodule '{}' is not initialized; initialize it with Git before opening it.",
                    path.display()
                ),
            ));
        }
        let repository = Self::open(&root)?;
        if std::fs::canonicalize(repository.root())? != std::fs::canonicalize(&root)? {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "submodule path is not a repository root",
            ));
        }
        Ok(repository)
    }

    pub fn head_label(&self) -> io::Result<String> {
        let branch = git_command()
            .args(["symbolic-ref", "--quiet", "HEAD"])
            .current_dir(&self.root)
            .output()?;
        if branch.status.success() {
            return Ok(String::from_utf8_lossy(&branch.stdout)
                .trim()
                .strip_prefix("refs/heads/")
                .ok_or_else(|| {
                    io::Error::new(io::ErrorKind::InvalidData, "HEAD is not a local branch")
                })?
                .to_owned());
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

    pub fn warn_before_detached_commit(&self) -> io::Result<bool> {
        let branch = git_command()
            .args(["symbolic-ref", "--quiet", "HEAD"])
            .current_dir(&self.root)
            .output()?;
        if branch.status.success() || self.git_dir.join("rebase-merge/head-name").is_file() {
            return Ok(false);
        }
        if branch.status.code() != Some(1) {
            return Err(io::Error::other(format!(
                "could not determine whether HEAD is detached: {}",
                String::from_utf8_lossy(&branch.stderr).trim()
            )));
        }

        let output = git_config_output(
            Some(&self.root),
            &["--type=bool", "--get", "gui.warndetachedcommit"],
        )?;
        if output.status.code() == Some(1) {
            return Ok(true);
        }
        let output = checked_output(output, "read gui.warndetachedcommit")?;
        match output.stdout.as_slice() {
            b"true\n" => Ok(true),
            b"false\n" => Ok(false),
            _ => Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Git returned an invalid gui.warndetachedcommit boolean",
            )),
        }
    }

    pub fn prune_during_fetch(&self) -> io::Result<bool> {
        let output = git_config_output(
            Some(&self.root),
            &["--type=bool", "--get", "gui.pruneduringfetch"],
        )?;
        if output.status.code() == Some(1) {
            return Ok(false);
        }
        let output = checked_output(output, "read gui.pruneduringfetch")?;
        match output.stdout.as_slice() {
            b"true\n" => Ok(true),
            b"false\n" => Ok(false),
            _ => Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Git returned an invalid gui.pruneduringfetch boolean",
            )),
        }
    }

    pub fn match_tracking_branch(&self) -> io::Result<bool> {
        let output = git_config_output(
            Some(&self.root),
            &["--type=bool", "--get", "gui.matchtrackingbranch"],
        )?;
        if output.status.code() == Some(1) {
            return Ok(false);
        }
        let output = checked_output(output, "read gui.matchtrackingbranch")?;
        match output.stdout.as_slice() {
            b"true\n" => Ok(true),
            b"false\n" => Ok(false),
            _ => Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Git returned an invalid gui.matchtrackingbranch boolean",
            )),
        }
    }

    pub fn trust_modification_time(&self) -> io::Result<bool> {
        let output = git_config_output(
            Some(&self.root),
            &["--type=bool", "--get", "gui.trustmtime"],
        )?;
        if output.status.code() == Some(1) {
            return Ok(false);
        }

        let output = checked_output(output, "read gui.trustmtime")?;
        match output.stdout.as_slice() {
            b"true\n" => Ok(true),
            b"false\n" => Ok(false),
            _ => Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Git returned an invalid gui.trustmtime boolean",
            )),
        }
    }

    pub fn autosize_file_lists(&self) -> io::Result<bool> {
        let output = git_config_output(
            Some(&self.root),
            &["--type=bool", "--get", "gui.autosizefilelists"],
        )?;
        if output.status.code() == Some(1) {
            return Ok(true);
        }

        let output = checked_output(output, "read gui.autosizefilelists")?;
        match output.stdout.as_slice() {
            b"true\n" => Ok(true),
            b"false\n" => Ok(false),
            _ => Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Git returned an invalid gui.autosizefilelists boolean",
            )),
        }
    }

    pub fn tab_size(&self) -> io::Result<u8> {
        let output = git_config_output(Some(&self.root), &["--get", "gui.tabsize"])?;
        if output.status.code() == Some(1) {
            return Ok(8);
        }
        let output = checked_output(output, "read gui.tabsize")?;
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

    pub fn commit_message_width(&self) -> io::Result<u8> {
        let output = git_config_output(Some(&self.root), &["--get", "gui.commitmsgwidth"])?;
        if output.status.code() == Some(1) {
            return Ok(75);
        }
        let output = checked_output(output, "read gui.commitmsgwidth")?;
        let value = String::from_utf8_lossy(&output.stdout)
            .trim()
            .parse::<u8>()
            .map_err(|error| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("Invalid gui.commitmsgwidth: {error}"),
                )
            })?;
        if value > 99 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("gui.commitmsgwidth must be between 0 and 99, got {value}"),
            ));
        }
        Ok(value)
    }

    pub fn commit_comment_prefix(&self) -> io::Result<String> {
        for key in ["core.commentstring", "core.commentchar"] {
            let output = git_config_output(Some(&self.root), &["--null", "--get", key])?;
            if output.status.code() == Some(1) {
                continue;
            }
            let output = checked_output(output, key)?;
            let value = output.stdout.strip_suffix(b"\0").ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("Git returned malformed {key} output"),
                )
            })?;
            let value = String::from_utf8(value.to_vec())
                .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
            if !value.is_empty() {
                return Ok(value);
            }
        }
        Ok("#".to_owned())
    }

    pub fn new_branch_template(&self) -> io::Result<String> {
        let output = git_config_output(
            Some(&self.root),
            &["--null", "--get", "gui.newbranchtemplate"],
        )?;
        if output.status.code() == Some(1) {
            return Ok(String::new());
        }
        let output = checked_output(output, "read gui.newbranchtemplate")?;
        let value = output.stdout.strip_suffix(b"\0").ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                "Git returned malformed gui.newbranchtemplate output",
            )
        })?;
        String::from_utf8(value.to_vec())
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
    }

    pub fn browser_command(&self) -> io::Result<String> {
        let output = git_config_output(Some(&self.root), &["--null", "--get", "gui.browser"])?;
        if output.status.code() == Some(1) {
            return Ok(String::new());
        }
        let output = checked_output(output, "read gui.browser")?;
        let value = output.stdout.strip_suffix(b"\0").ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                "Git returned malformed gui.browser output",
            )
        })?;
        String::from_utf8(value.to_vec())
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
    }

    pub fn blame_copy_options(&self) -> io::Result<(bool, u16)> {
        let fast_output = git_config_output(
            Some(&self.root),
            &["--type=bool", "--get", "gui.fastcopyblame"],
        )?;
        let fast = if fast_output.status.code() == Some(1) {
            false
        } else {
            let output = checked_output(fast_output, "read gui.fastcopyblame")?;
            match output.stdout.as_slice() {
                b"true\n" => true,
                b"false\n" => false,
                _ => {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "Git returned an invalid gui.fastcopyblame boolean",
                    ));
                }
            }
        };

        let threshold_output =
            git_config_output(Some(&self.root), &["--get", "gui.copyblamethreshold"])?;
        let threshold = if threshold_output.status.code() == Some(1) {
            40
        } else {
            let output = checked_output(threshold_output, "read gui.copyblamethreshold")?;
            String::from_utf8_lossy(&output.stdout)
                .trim()
                .parse::<u16>()
                .map_err(|error| {
                    io::Error::new(
                        io::ErrorKind::InvalidData,
                        format!("Invalid gui.copyblamethreshold: {error}"),
                    )
                })?
        };
        if !(20..=200).contains(&threshold) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("gui.copyblamethreshold must be between 20 and 200, got {threshold}"),
            ));
        }
        Ok((fast, threshold))
    }

    pub fn blame_history_context(&self) -> io::Result<u16> {
        let output = git_config_output(Some(&self.root), &["--get", "gui.blamehistoryctx"])?;
        let value = if output.status.code() == Some(1) {
            7
        } else {
            let output = checked_output(output, "read gui.blamehistoryctx")?;
            String::from_utf8_lossy(&output.stdout)
                .trim()
                .parse::<u16>()
                .map_err(|error| {
                    io::Error::new(
                        io::ErrorKind::InvalidData,
                        format!("Invalid gui.blamehistoryctx: {error}"),
                    )
                })?
        };
        if value > 300 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("gui.blamehistoryctx must be between 0 and 300, got {value}"),
            ));
        }
        Ok(value)
    }

    pub fn blame_history_arguments(&self, commit_id: &str) -> io::Result<Vec<String>> {
        let (timestamp, radius) = self.blame_history_window(commit_id)?;
        let mut arguments = vec![format!("--select-commit={commit_id}")];
        if radius > 0 {
            let seconds = i64::from(radius) * 86_400;
            arguments.push(format!("--after=@{}", timestamp.saturating_sub(seconds)));
            arguments.push(format!("--before=@{}", timestamp.saturating_add(seconds)));
        }
        arguments.push(commit_id.to_owned());
        arguments.push("HEAD".to_owned());
        Ok(arguments)
    }

    pub fn blame_history_commits(&self, commit_id: &str) -> io::Result<(u16, Vec<CommitSummary>)> {
        let (timestamp, radius) = self.blame_history_window(commit_id)?;
        let mut command = git_command();
        command
            .arg("log")
            .arg("-z")
            .arg("--format=%H%x00%h%x00%s%x00%an%x00%as");
        if radius > 0 {
            let seconds = i64::from(radius) * 86_400;
            command
                .arg(format!("--after=@{}", timestamp.saturating_sub(seconds)))
                .arg(format!("--before=@{}", timestamp.saturating_add(seconds)));
        }
        let output = command
            .arg(commit_id)
            .arg("HEAD")
            .current_dir(&self.root)
            .output()?;
        let output = checked_output(output, "read blame history commits")?;
        Ok((radius, parse_commit_summaries(&output.stdout)?))
    }

    fn blame_history_window(&self, commit_id: &str) -> io::Result<(i64, u16)> {
        if commit_id.trim().is_empty() || commit_id.starts_with('-') {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid commit ID for blame history",
            ));
        }
        let timestamp = checked_output(
            git_command()
                .args(["show", "-s", "--format=%ct", commit_id])
                .current_dir(&self.root)
                .output()?,
            "read blamed commit timestamp",
        )?;
        let timestamp = String::from_utf8_lossy(&timestamp.stdout)
            .trim()
            .parse::<i64>()
            .map_err(|error| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("Invalid blamed commit timestamp: {error}"),
                )
            })?;
        Ok((timestamp, self.blame_history_context()?))
    }

    pub fn open_blame_history(&self, commit_id: &str) -> io::Result<()> {
        background_command("gitk")
            .args(self.blame_history_arguments(commit_id)?)
            .args(["--", "--"])
            .current_dir(&self.root)
            .spawn()?;
        Ok(())
    }

    pub fn explore_working_copy(&self) -> io::Result<()> {
        #[cfg(windows)]
        {
            background_command("explorer.exe")
                .arg(std::fs::canonicalize(&self.root)?)
                .spawn()?;
        }
        #[cfg(target_os = "macos")]
        {
            background_command("open").arg(&self.root).spawn()?;
        }
        #[cfg(all(unix, not(target_os = "macos")))]
        {
            background_command("xdg-open").arg(&self.root).spawn()?;
        }
        Ok(())
    }

    pub fn open_working_copy_file(&self, path: &Path) -> io::Result<()> {
        let file = self.working_copy_file(path)?;
        #[cfg(windows)]
        background_command("explorer.exe").arg(file).spawn()?;
        #[cfg(target_os = "macos")]
        background_command("open").arg(file).spawn()?;
        #[cfg(all(unix, not(target_os = "macos")))]
        background_command("xdg-open").arg(file).spawn()?;
        Ok(())
    }

    pub fn working_copy_file(&self, path: &Path) -> io::Result<PathBuf> {
        if path.as_os_str().is_empty()
            || path.is_absolute()
            || path
                .components()
                .any(|component| matches!(component, std::path::Component::ParentDir))
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "selected file escapes the working copy",
            ));
        }
        let root = std::fs::canonicalize(&self.root)?;
        let file = self.root.join(path);
        let file = std::fs::canonicalize(&file).map_err(|error| {
            if error.kind() == io::ErrorKind::NotFound {
                io::Error::new(
                    io::ErrorKind::NotFound,
                    format!("cannot open missing working-tree file: {}", path.display()),
                )
            } else {
                error
            }
        })?;
        if !file.starts_with(&root) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "selected file escapes the working copy",
            ));
        }
        Ok(file)
    }

    pub fn open_git_bash(&self) -> io::Result<()> {
        #[cfg(windows)]
        {
            let install_root = std::env::var_os("ProgramW6432")
                .map(PathBuf::from)
                .or_else(|| std::env::var_os("ProgramFiles").map(PathBuf::from))
                .unwrap_or_else(|| PathBuf::from(r"C:\Program Files"));
            let git_bash = std::path::Path::new(r"C:\git-bash.exe");
            if git_bash.exists() {
                background_command(git_bash)
                    .current_dir(&self.root)
                    .spawn()?;
            } else if let Some(program) = [
                (install_root.clone(), "Git\\git-bash.exe"),
                (PathBuf::from(r"C:\Program Files"), "Git\\git-bash.exe"),
                (
                    PathBuf::from(r"C:\Program Files (x86)"),
                    "Git\\git-bash.exe",
                ),
            ]
            .into_iter()
            .map(|(root, child)| root.join(child))
            .find(|candidate| candidate.is_file())
            {
                background_command(program)
                    .current_dir(&self.root)
                    .spawn()?;
            } else {
                background_command("cmd.exe")
                    .args(["/c", "start", "Git Bash"])
                    .arg("bash")
                    .args(["--login", "-l"])
                    .current_dir(&self.root)
                    .spawn()?;
            }
        }
        #[cfg(not(windows))]
        {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "Git Bash is available only on Windows",
            ));
        }
        Ok(())
    }

    pub fn visualize_history(&self, revision: Option<&str>) -> io::Result<()> {
        let mut command = background_command("gitk");
        if let Some(revision) = revision {
            command.arg(revision);
        } else {
            command.arg("--all");
        }
        command.args(["--", "--"]).current_dir(&self.root).spawn()?;
        Ok(())
    }

    pub fn branches(&self) -> io::Result<Vec<String>> {
        let output = self.git_output([
            OsStr::new("for-each-ref"),
            OsStr::new("--format=%(refname:strip=2)"),
            OsStr::new("refs/heads"),
        ])?;
        Ok(String::from_utf8_lossy(&output.stdout)
            .lines()
            .map(str::to_owned)
            .collect())
    }

    pub fn branches_and_remote_tracking(&self) -> io::Result<(Vec<String>, Vec<String>)> {
        let output = self.git_output([
            OsStr::new("for-each-ref"),
            OsStr::new("--format=%(refname)"),
            OsStr::new("refs/heads"),
            OsStr::new("refs/remotes"),
        ])?;
        let mut branches = Vec::new();
        let mut remote_branches = Vec::new();
        for reference in String::from_utf8_lossy(&output.stdout).lines() {
            if let Some(branch) = reference.strip_prefix("refs/heads/") {
                branches.push(branch.to_owned());
            } else if reference.starts_with("refs/remotes/") && !reference.ends_with("/HEAD") {
                remote_branches.push(reference.to_owned());
            }
        }
        Ok((branches, remote_branches))
    }

    pub fn gui_tools(&self) -> io::Result<Vec<GuiTool>> {
        let output =
            git_config_output(Some(&self.root), &["--null", "--get-regexp", r"^guitool\."])?;
        if !output.status.success() {
            if output.status.code() == Some(1) {
                return Ok(Vec::new());
            }
            return Err(io::Error::other(format!(
                "read Git GUI tool configuration: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            )));
        }
        let mut values = std::collections::BTreeMap::new();
        for entry in output
            .stdout
            .split(|byte| *byte == 0)
            .filter(|entry| !entry.is_empty())
        {
            let separator = entry
                .iter()
                .position(|byte| *byte == b'\n')
                .ok_or_else(|| {
                    io::Error::new(
                        io::ErrorKind::InvalidData,
                        "Git returned malformed GUI tool configuration",
                    )
                })?;
            let (key, value) = entry.split_at(separator);
            let value = &value[1..];
            let key_text = String::from_utf8_lossy(key).into_owned();
            let key_normalized = key_text.to_ascii_lowercase();
            let value = String::from_utf8_lossy(value).into_owned();
            values.insert(key_normalized, (key_text, value));
        }
        let mut tools = std::collections::BTreeMap::new();
        for (key, (original_key, command)) in &values {
            let Some(name) = key
                .strip_prefix("guitool.")
                .and_then(|key| key.strip_suffix(".cmd"))
            else {
                continue;
            };
            let original_name = original_key
                .strip_prefix("guitool.")
                .and_then(|key| key.strip_suffix(".cmd"))
                .unwrap_or(name);
            let value = |suffix: &str| {
                values
                    .get(&format!("guitool.{name}.{suffix}"))
                    .map(|(_, value)| value.clone())
            };
            let boolean = |suffix: &str| -> io::Result<bool> {
                match value(suffix)
                    .as_deref()
                    .map(str::trim)
                    .map(str::to_ascii_lowercase)
                {
                    None => Ok(false),
                    Some(value) if matches!(value.as_str(), "true" | "yes" | "on" | "1") => {
                        Ok(true)
                    }
                    Some(value) if matches!(value.as_str(), "false" | "no" | "off" | "0") => {
                        Ok(false)
                    }
                    Some(value) => Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        format!("invalid boolean guitool.{original_name}.{suffix}: {value}"),
                    )),
                }
            };
            let tool = GuiTool {
                name: original_name.to_owned(),
                command: command.clone(),
                title: value("title"),
                prompt: value("prompt"),
                confirm: boolean("confirm")?,
                needs_file: boolean("needsfile")?,
                no_console: boolean("noconsole")?,
                no_rescan: boolean("norescan")?,
                arg_prompt: value("argprompt").filter(|value| !value.is_empty()),
                rev_prompt: value("revprompt").filter(|value| !value.is_empty()),
                rev_unmerged: boolean("revunmerged")?,
            };
            tools.insert(name.to_owned(), tool);
        }
        Ok(tools.into_values().collect())
    }

    pub fn gui_tool_config_scopes(&self) -> io::Result<Vec<GuiToolConfigScope>> {
        let mut scopes = std::collections::BTreeMap::new();
        for (scope, option) in [
            ("local", "--local"),
            ("global", "--global"),
            ("system", "--system"),
        ] {
            let output = git_config_output(
                Some(&self.root),
                &[option, "--null", "--get-regexp", r"^guitool\..*\.cmd$"],
            )?;
            if !output.status.success() && output.status.code() != Some(1) {
                return Err(io::Error::other(format!(
                    "read {scope} Git GUI tool configuration: {}",
                    String::from_utf8_lossy(&output.stderr).trim()
                )));
            }
            for entry in output
                .stdout
                .split(|byte| *byte == 0)
                .filter(|entry| !entry.is_empty())
            {
                let key = entry.split(|byte| *byte == b'\n').next().ok_or_else(|| {
                    io::Error::new(
                        io::ErrorKind::InvalidData,
                        "Git returned malformed GUI tool configuration",
                    )
                })?;
                let key = String::from_utf8_lossy(key);
                let Some(name) = key
                    .strip_prefix("guitool.")
                    .and_then(|key| key.strip_suffix(".cmd"))
                else {
                    continue;
                };
                let entry =
                    scopes
                        .entry(name.to_ascii_lowercase())
                        .or_insert_with(|| GuiToolConfigScope {
                            name: name.to_owned(),
                            local: false,
                            global: false,
                            system: false,
                        });
                match scope {
                    "local" => entry.local = true,
                    "global" => entry.global = true,
                    "system" => entry.system = true,
                    _ => unreachable!(),
                }
            }
        }
        Ok(scopes.into_values().collect())
    }

    pub fn add_gui_tool(&self, tool: &GuiTool, global: bool) -> io::Result<()> {
        Self::validate_gui_tool_name(&tool.name)?;
        if tool.command.trim().is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "tool command cannot be empty",
            ));
        }
        if self
            .gui_tools()?
            .iter()
            .any(|existing| existing.name.eq_ignore_ascii_case(&tool.name))
        {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                format!("Git GUI tool '{}' already exists", tool.name),
            ));
        }
        let scope = if global { "--global" } else { "--local" };
        let prefix = format!("guitool.{}", tool.name);
        let mut values = vec![
            (format!("{prefix}.cmd"), tool.command.clone()),
            (format!("{prefix}.confirm"), Self::bool_config(tool.confirm)),
            (
                format!("{prefix}.needsfile"),
                Self::bool_config(tool.needs_file),
            ),
            (
                format!("{prefix}.noconsole"),
                Self::bool_config(tool.no_console),
            ),
            (
                format!("{prefix}.norescan"),
                Self::bool_config(tool.no_rescan),
            ),
            (
                format!("{prefix}.revunmerged"),
                Self::bool_config(tool.rev_unmerged),
            ),
        ];
        for (suffix, value) in [
            ("title", tool.title.as_deref()),
            ("prompt", tool.prompt.as_deref()),
            ("argprompt", tool.arg_prompt.as_deref()),
            ("revprompt", tool.rev_prompt.as_deref()),
        ] {
            if let Some(value) = value.filter(|value| !value.is_empty()) {
                values.push((format!("{prefix}.{suffix}"), value.to_owned()));
            }
        }
        for (key, value) in values {
            let output =
                git_config_output(Some(&self.root), &[scope, "--replace-all", &key, &value])?;
            if !output.status.success() {
                return Err(io::Error::other(format!(
                    "write Git GUI tool setting '{key}': {}",
                    String::from_utf8_lossy(&output.stderr).trim()
                )));
            }
        }
        Ok(())
    }

    pub fn remove_gui_tool(&self, name: &str) -> io::Result<()> {
        let scope = self
            .gui_tool_config_scopes()?
            .into_iter()
            .find(|scope| scope.name.eq_ignore_ascii_case(name))
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::NotFound,
                    format!("Git GUI tool '{name}' is not configured"),
                )
            })?;
        if !scope.local && !scope.global {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!("Git GUI tool '{name}' is defined by system configuration"),
            ));
        }
        let mut options = Vec::new();
        if scope.local {
            options.push("--local");
        }
        if scope.global {
            options.push("--global");
        }
        for option in options {
            let output = git_config_output(
                Some(&self.root),
                &[option, "--remove-section", &format!("guitool.{name}")],
            )?;
            if !output.status.success() {
                return Err(io::Error::other(format!(
                    "remove {option} Git GUI tool '{name}': {}",
                    String::from_utf8_lossy(&output.stderr).trim()
                )));
            }
        }
        Ok(())
    }

    pub fn base_branch(&self) -> io::Result<Option<String>> {
        self.base_branch_among(&self.branches()?)
    }

    /// Like [`Self::base_branch`], using an already loaded list of local branches.
    pub fn base_branch_among(&self, branches: &[String]) -> io::Result<Option<String>> {
        let output = git_config_output(Some(&self.root), &["--get", "gui.basebranches"])?;
        let candidates = if output.status.success() {
            String::from_utf8_lossy(&output.stdout)
                .split_whitespace()
                .map(str::to_owned)
                .collect::<Vec<_>>()
        } else if output.status.code() == Some(1) {
            ["trunk", "production", "master", "main"]
                .into_iter()
                .map(str::to_owned)
                .collect()
        } else {
            return Err(io::Error::other(format!(
                "read gui.basebranches: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            )));
        };
        Ok(candidates
            .into_iter()
            .find(|candidate| branches.iter().any(|branch| branch == candidate)))
    }

    pub fn unmerged_revisions(&self) -> io::Result<Vec<String>> {
        let head = git_command()
            .args(["rev-parse", "--verify", "HEAD"])
            .current_dir(&self.root)
            .output()?;
        let has_head = head.status.success();
        if !has_head {
            let symbolic_head = git_command()
                .args(["symbolic-ref", "--quiet", "HEAD"])
                .current_dir(&self.root)
                .output()?;
            if !symbolic_head.status.success() {
                checked_output(head, "verify current revision")?;
            }
        }
        let mut revisions = git_command();
        revisions.arg("rev-list").arg("--all");
        if has_head {
            revisions.args(["--not", "HEAD"]);
        }
        let output = revisions.current_dir(&self.root).output()?;
        let output = checked_output(output, "list unmerged revisions")?;
        let unmerged: std::collections::HashSet<_> = String::from_utf8_lossy(&output.stdout)
            .lines()
            .map(str::to_owned)
            .collect();
        if unmerged.is_empty() {
            return Ok(Vec::new());
        }
        let output = self.git_output([
            OsStr::new("for-each-ref"),
            OsStr::new("--format=%(refname) %(objectname) %(*objectname)"),
            OsStr::new("refs/heads"),
            OsStr::new("refs/remotes"),
            OsStr::new("refs/tags"),
        ])?;
        Ok(String::from_utf8_lossy(&output.stdout)
            .lines()
            .filter_map(|line| {
                let mut fields = line.split_whitespace();
                let name = fields.next()?;
                let object = fields.next()?;
                let peeled = fields.next().unwrap_or_default();
                let commit = if peeled.is_empty() { object } else { peeled };
                unmerged.contains(commit).then(|| name.to_owned())
            })
            .collect())
    }

    pub fn run_gui_tool(
        &self,
        tool: &GuiTool,
        command: &str,
        filename: &str,
        filenames: &str,
        current_branch: &str,
        args: &str,
        revision: &str,
    ) -> io::Result<Output> {
        let alias = format!("alias.git-gui-rust-tool=!{command}");
        git_command()
            .arg("-c")
            .arg(alias)
            .arg("git-gui-rust-tool")
            .current_dir(&self.root)
            .env("GIT_GUITOOL", &tool.name)
            .env("FILENAME", filename)
            .env("FILENAMES", filenames)
            .env("CUR_BRANCH", current_branch)
            .env("ARGS", args)
            .env("REVISION", revision)
            .output()
    }

    fn validate_gui_tool_name(name: &str) -> io::Result<()> {
        if name.trim().is_empty()
            || name
                .chars()
                .any(|character| "~?*&[\0\"\\{".contains(character))
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "tool name is empty or contains an unsupported character",
            ));
        }
        Ok(())
    }

    fn bool_config(value: bool) -> String {
        if value { "true" } else { "false" }.to_owned()
    }

    pub fn remote_tracking_branches(&self) -> io::Result<Vec<String>> {
        let output = self.git_output([
            OsStr::new("for-each-ref"),
            OsStr::new("--format=%(refname)"),
            OsStr::new("refs/remotes"),
        ])?;
        Ok(String::from_utf8_lossy(&output.stdout)
            .lines()
            .filter(|branch| !branch.ends_with("/HEAD"))
            .map(str::to_owned)
            .collect())
    }

    pub fn ado_organization(&self) -> io::Result<Option<String>> {
        for (_, remote) in self.remote_urls()? {
            if let Some(organization) = ado_organization_from_remote(&remote) {
                return Ok(Some(organization));
            }
        }
        Ok(None)
    }

    pub fn ado_repository_web_url(&self) -> io::Result<Option<String>> {
        let remotes = self.remote_urls()?;
        if let Some(origin) = remotes.iter().find_map(|(name, url)| {
            (name == "remote.origin.url")
                .then(|| ado_repository_web_url_from_remote(url))
                .flatten()
        }) {
            return Ok(Some(origin));
        }
        for (_, remote) in &remotes {
            if let Some(url) = ado_repository_web_url_from_remote(remote) {
                return Ok(Some(url));
            }
        }
        Ok(None)
    }

    fn remote_urls(&self) -> io::Result<Vec<(String, String)>> {
        let output = git_config_output(Some(&self.root), &["--get-regexp", r"^remote\..*\.url$"])?;
        if !output.status.success() {
            if output.status.code() == Some(1) {
                return Ok(Vec::new());
            }
            return Err(io::Error::other(format!(
                "could not read repository remotes: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            )));
        }
        let mut remotes: Vec<_> = String::from_utf8_lossy(&output.stdout)
            .lines()
            .filter_map(|line| {
                let (key, remote) = line.split_once(' ')?;
                Some((key.to_owned(), remote.to_owned()))
            })
            .collect();
        remotes.sort_by(|left, right| left.0.cmp(&right.0));
        Ok(remotes)
    }

    pub fn head_commit_id(&self) -> io::Result<Option<String>> {
        let output = git_command()
            .args(["rev-parse", "--verify", "HEAD"])
            .current_dir(&self.root)
            .output()?;
        if !output.status.success() {
            return Ok(None);
        }
        let id = String::from_utf8_lossy(&output.stdout).trim().to_owned();
        Ok((!id.is_empty()).then_some(id))
    }

    pub fn last_commit_author(&self) -> io::Result<Option<String>> {
        Ok(self.last_commit_metadata()?.map(|metadata| metadata.author))
    }

    pub fn last_commit_metadata(&self) -> io::Result<Option<LastCommitMetadata>> {
        if self.head_commit_id()?.is_none() {
            return Ok(None);
        }
        let output = self.git_output([
            OsStr::new("log"),
            OsStr::new("-1"),
            OsStr::new("--format=%an <%ae>%x00%ai%x00%P"),
        ])?;
        let decoded = String::from_utf8_lossy(&output.stdout);
        let mut fields = decoded.trim_end_matches('\n').split('\0');
        let Some(author) = fields.next().filter(|value| !value.is_empty()) else {
            return Ok(None);
        };
        let Some(author_date) = fields.next().filter(|value| !value.is_empty()) else {
            return Err(io::Error::other("read previous commit author date"));
        };
        let parents = fields.next().unwrap_or_default();
        Ok(Some(LastCommitMetadata {
            author: author.to_owned(),
            author_date: author_date.to_owned(),
            parent_count: parents.split_whitespace().count(),
        }))
    }

    pub fn worktrees(&self) -> io::Result<Vec<WorktreeInfo>> {
        let output = git_command()
            .args(["worktree", "list", "--porcelain", "-z"])
            .current_dir(&self.root)
            .output()?;
        let output = checked_output(output, "list repository worktrees")?;
        parse_worktrees(&output.stdout)
    }

    pub fn open_worktree(&self, path: &Path) -> io::Result<Self> {
        let worktree = self
            .worktrees()?
            .into_iter()
            .find(|worktree| worktree.path == path)
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::NotFound,
                    "worktree is not linked to this repository",
                )
            })?;
        if worktree.bare || worktree.prunable || !worktree.path.is_dir() {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                "worktree is bare, prunable, or no longer exists",
            ));
        }
        Self::open(&worktree.path)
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
        parse_commit_summaries(&output.stdout)
    }

    pub fn revision_summary(&self, revision: &str) -> io::Result<CommitSummary> {
        let revision = revision.trim();
        if revision.is_empty() || revision.starts_with('-') {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid revision for commit summary",
            ));
        }
        let output = git_command()
            .args(["show", "-s", "-z", "--format=%H%x00%h%x00%s%x00%an%x00%as"])
            .arg(format!("{revision}^{{commit}}"))
            .current_dir(&self.root)
            .output()?;
        let output = checked_output(output, "read revision summary")?;
        parse_commit_summaries(&output.stdout)?
            .into_iter()
            .next()
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    "revision did not resolve to a commit",
                )
            })
    }

    pub fn commit_diff(&self, hash: &str) -> io::Result<String> {
        if !is_full_object_id(hash) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "commit ID must be a full Git object hash",
            ));
        }

        let output = git_command()
            .args([
                "show",
                "--format=fuller",
                "--encoding=UTF-8",
                "--no-ext-diff",
                "--no-color",
            ])
            .arg(if self.textconv_enabled()? {
                "--textconv"
            } else {
                "--no-textconv"
            })
            .arg(hash)
            .current_dir(&self.root)
            .output()?;
        let output = checked_output(output, "read commit diff")?;
        decode_diff_output(output.stdout)
    }

    pub fn tree_files(&self, revision: &str) -> io::Result<Vec<TreeFile>> {
        self.tree_entries(revision).map(|entries| {
            entries
                .into_iter()
                .filter(|entry| !entry.is_submodule)
                .collect()
        })
    }

    pub fn tree_submodules(&self, revision: &str) -> io::Result<Vec<TreeFile>> {
        self.tree_entries(revision).map(|entries| {
            entries
                .into_iter()
                .filter(|entry| entry.is_submodule)
                .collect()
        })
    }

    pub fn tree_entries_with_submodules(&self, revision: &str) -> io::Result<Vec<TreeFile>> {
        let mut entries = self.tree_entries(revision)?;
        let mut expanded = Vec::new();
        let mut visited = HashSet::new();
        if let Some(entry) = entries.first() {
            visited.insert((self.root.clone(), entry.commit_id.clone()));
        } else {
            let commit = self.git_output([
                "rev-parse",
                "--verify",
                "--end-of-options",
                &format!("{revision}^{{commit}}"),
            ])?;
            visited.insert((
                self.root.clone(),
                String::from_utf8_lossy(&commit.stdout).trim().to_owned(),
            ));
        }
        Self::expand_submodule_tree_entries(
            self,
            Path::new(""),
            &mut entries,
            &mut expanded,
            &mut visited,
            0,
        )?;
        expanded.sort_by(|left, right| left.path.cmp(&right.path));
        Ok(expanded)
    }

    fn expand_submodule_tree_entries(
        repository: &Repository,
        prefix: &Path,
        entries: &mut Vec<TreeFile>,
        expanded: &mut Vec<TreeFile>,
        visited: &mut HashSet<(PathBuf, String)>,
        depth: usize,
    ) -> io::Result<()> {
        if depth >= 32 {
            return Ok(());
        }
        for mut entry in entries.drain(..) {
            entry.path = prefix.join(entry.path);
            expanded.push(entry.clone());
            if !entry.is_submodule
                || !visited.insert((repository.root.clone(), entry.object_id.clone()))
            {
                continue;
            }
            let relative = entry.repository_path.clone();
            let Ok(nested) = repository.open_submodule(&relative) else {
                continue;
            };
            let Ok(mut nested_entries) = nested.tree_entries(&entry.object_id) else {
                continue;
            };
            Self::expand_submodule_tree_entries(
                &nested,
                &entry.path,
                &mut nested_entries,
                expanded,
                visited,
                depth + 1,
            )?;
        }
        Ok(())
    }

    fn tree_entries(&self, revision: &str) -> io::Result<Vec<TreeFile>> {
        let tree = self.git_output([
            "rev-parse",
            "--verify",
            "--end-of-options",
            &format!("{revision}^{{commit}}"),
        ])?;
        let tree = String::from_utf8_lossy(&tree.stdout);
        let output = self.git_output(["ls-tree", "-r", "-z", "--full-tree", tree.trim()])?;
        let mut files = Vec::new();
        for record in output
            .stdout
            .split(|byte| *byte == 0)
            .filter(|record| !record.is_empty())
        {
            let separator = record
                .iter()
                .position(|byte| *byte == b'\t')
                .ok_or_else(|| {
                    io::Error::new(io::ErrorKind::InvalidData, "invalid Git tree record")
                })?;
            let header = std::str::from_utf8(&record[..separator])
                .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
            let fields: Vec<_> = header.split(' ').collect();
            if fields.len() != 3 || !is_full_object_id(fields[2]) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "invalid Git tree object",
                ));
            }
            if fields[1] == "blob" || fields[1] == "commit" {
                let path = path_from_git_bytes(&record[separator + 1..])?;
                files.push(TreeFile {
                    path: path.clone(),
                    repository_path: path,
                    object_id: fields[2].to_owned(),
                    commit_id: tree.trim().to_owned(),
                    is_submodule: fields[1] == "commit",
                    repository_root: self.root.clone(),
                });
            }
        }
        Ok(files)
    }

    pub fn working_tree_files(&self) -> io::Result<Vec<PathBuf>> {
        let output = git_command()
            .args([
                "ls-files",
                "--cached",
                "--others",
                "--exclude-standard",
                "-z",
            ])
            .current_dir(&self.root)
            .output()?;
        let output = checked_output(output, "list working-tree files")?;
        let mut files = Vec::new();
        for record in output
            .stdout
            .split(|byte| *byte == 0)
            .filter(|r| !r.is_empty())
        {
            let path = path_from_git_bytes(record)?;
            validate_repo_relative(&path)?;
            match std::fs::symlink_metadata(self.root.join(&path)) {
                Ok(metadata) if metadata.file_type().is_file() => files.push(path),
                Ok(_) => {}
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(error),
            }
        }
        files.sort();
        Ok(files)
    }

    pub fn working_tree_files_with_submodules(&self) -> io::Result<Vec<WorkingTreeFile>> {
        let mut files = Vec::new();
        let mut visited = HashSet::new();
        self.expand_working_tree_files(Path::new(""), &mut files, &mut visited, 0)?;
        files.sort_by(|left, right| left.path.cmp(&right.path));
        Ok(files)
    }

    fn expand_working_tree_files(
        &self,
        prefix: &Path,
        files: &mut Vec<WorkingTreeFile>,
        visited: &mut HashSet<PathBuf>,
        depth: usize,
    ) -> io::Result<()> {
        if depth >= 32 || !visited.insert(self.root.clone()) {
            return Ok(());
        }
        for path in self.working_tree_files()? {
            files.push(WorkingTreeFile {
                path: prefix.join(&path),
                repository_path: path,
                repository_root: self.root.clone(),
                is_submodule: false,
            });
        }
        for status in self
            .status()?
            .into_iter()
            .filter(|status| status.is_submodule)
        {
            let entry = WorkingTreeFile {
                path: prefix.join(&status.path),
                repository_path: status.path.clone(),
                repository_root: self.root.clone(),
                is_submodule: true,
            };
            files.push(entry.clone());
            let Ok(nested) = self.open_submodule(&status.path) else {
                continue;
            };
            nested.expand_working_tree_files(&entry.path, files, visited, depth + 1)?;
        }
        Ok(())
    }

    pub fn working_tree_file_contents(&self, path: &Path) -> io::Result<Vec<u8>> {
        validate_repo_relative(path)?;
        let full_path = self.root.join(path);
        let metadata = std::fs::symlink_metadata(&full_path)?;
        if !metadata.file_type().is_file() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "working-tree preview supports regular files only",
            ));
        }
        std::fs::read(full_path)
    }

    pub fn blob_contents(&self, object_id: &str) -> io::Result<Vec<u8>> {
        if !is_full_object_id(object_id) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "blob ID must be a full Git object hash",
            ));
        }
        Ok(self.git_output(["cat-file", "blob", object_id])?.stdout)
    }

    pub fn blame_file(&self, commit_id: &str, path: &Path) -> io::Result<Vec<BlameLine>> {
        if !is_full_object_id(commit_id)
            || path.as_os_str().is_empty()
            || path
                .components()
                .any(|component| !matches!(component, Component::Normal(_)))
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "blame requires a commit ID and a repository-relative file path",
            ));
        }
        let (fast_copy_blame, threshold) = self.blame_copy_options()?;
        let mut command = git_command();
        command
            .args([
                "--literal-pathspecs",
                "blame",
                "--line-porcelain",
                "--encoding=UTF-8",
                if self.textconv_enabled()? {
                    "--textconv"
                } else {
                    "--no-textconv"
                },
            ])
            .current_dir(&self.root);
        if !fast_copy_blame {
            command.arg("-C");
        }
        command
            .arg(format!("-C{threshold}"))
            .arg("-w")
            .arg(commit_id)
            .arg("--")
            .arg(path);
        let output = checked_output(command.output()?, "read blame")?;
        let text = std::str::from_utf8(&output.stdout)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        if text.contains('\0') {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Blame is available only for UTF-8 text files without NUL bytes.",
            ));
        }
        let invalid = || io::Error::new(io::ErrorKind::InvalidData, "invalid Git blame record");
        let mut lines = text.split_terminator('\n');
        let mut result = Vec::new();
        while let Some(header) = lines.next() {
            let fields: Vec<_> = header.split(' ').collect();
            if !(3..=4).contains(&fields.len()) || !is_full_object_id(fields[0]) {
                return Err(invalid());
            }
            let original_line_number = fields[1].parse::<usize>().map_err(|_| invalid())?;
            let line_number = fields[2].parse::<usize>().map_err(|_| invalid())?;
            if original_line_number == 0 || line_number == 0 {
                return Err(invalid());
            }
            let mut author = None;
            let mut summary = None;
            let mut content = None;
            let mut original_path = None;
            let mut previous = None;
            for line in lines.by_ref() {
                if let Some(text) = line.strip_prefix('\t') {
                    content = Some(text.to_owned());
                    break;
                }
                if let Some(value) = line.strip_prefix("author ") {
                    author = Some(value.to_owned());
                } else if let Some(value) = line.strip_prefix("summary ") {
                    summary = Some(value.to_owned());
                } else if let Some(value) = line.strip_prefix("filename ") {
                    original_path = Some(parse_blame_path(value)?);
                } else if let Some(value) = line.strip_prefix("previous ") {
                    let (commit_id, path) = value.split_once(' ').ok_or_else(invalid)?;
                    if !is_full_object_id(commit_id) {
                        return Err(invalid());
                    }
                    previous = Some(BlameParent {
                        commit_id: commit_id.to_owned(),
                        path: parse_blame_path(path)?,
                    });
                }
            }
            result.push(BlameLine {
                commit_id: fields[0].to_owned(),
                author: author.ok_or_else(invalid)?,
                summary: summary.ok_or_else(invalid)?,
                original_line_number,
                original_path: original_path.ok_or_else(invalid)?,
                previous,
                line_number,
                text: content.ok_or_else(invalid)?,
            });
        }
        Ok(result)
    }

    pub fn blame_parent(&self, line: &BlameLine) -> io::Result<ParentBlame> {
        let parent = line.previous.as_ref().ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                "this line has no earlier file version (the file was introduced by its commit)",
            )
        })?;
        if !is_full_object_id(&line.commit_id)
            || !is_full_object_id(&parent.commit_id)
            || line.original_line_number == 0
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid blame location",
            ));
        }
        validate_repo_relative(&line.original_path)?;
        validate_repo_relative(&parent.path)?;
        let mut old_blob = OsString::from(format!("{}:", parent.commit_id));
        old_blob.push(&parent.path);
        let mut new_blob = OsString::from(format!("{}:", line.commit_id));
        new_blob.push(&line.original_path);
        let output = self.git_output([
            OsStr::new("diff"),
            OsStr::new("--no-ext-diff"),
            OsStr::new(if self.textconv_enabled()? {
                "--textconv"
            } else {
                "--no-textconv"
            }),
            OsStr::new("--no-color"),
            OsStr::new("--unified=0"),
            old_blob.as_os_str(),
            new_blob.as_os_str(),
            OsStr::new("--"),
        ])?;
        let diff = std::str::from_utf8(&output.stdout)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        let lines = self.blame_file(&parent.commit_id, &parent.path)?;
        let line_number = parent_blame_line(diff, line.original_line_number)
            .min(lines.len())
            .max(1);
        Ok(ParentBlame {
            commit_id: parent.commit_id.clone(),
            path: parent.path.clone(),
            line_number,
            lines,
        })
    }

    pub fn tags(&self) -> io::Result<Vec<String>> {
        let output =
            self.git_output(["for-each-ref", "--format=%(refname:strip=2)", "refs/tags"])?;
        Ok(String::from_utf8_lossy(&output.stdout)
            .lines()
            .map(str::to_owned)
            .collect())
    }

    pub fn create_tag(&self, name: &str, target: &str, message: Option<&str>) -> io::Result<()> {
        self.create_tag_inner(name, target, message, false)
    }

    pub fn create_signed_tag(&self, name: &str, target: &str, message: &str) -> io::Result<()> {
        self.create_tag_inner(name, target, Some(message), true)
    }

    fn create_tag_inner(
        &self,
        name: &str,
        target: &str,
        message: Option<&str>,
        signed: bool,
    ) -> io::Result<()> {
        if name.is_empty()
            || name.starts_with('-')
            || target.trim().is_empty()
            || message.is_some_and(|message| message.trim().is_empty())
            || (signed && message.is_none())
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "tag requires a valid name, a target commit, and a nonempty annotation if enabled",
            ));
        }
        self.git_output(["check-ref-format", &format!("refs/tags/{name}")])?;
        let target = self.git_output([
            "rev-parse",
            "--verify",
            "--end-of-options",
            &format!("{target}^{{commit}}"),
        ])?;
        let target = String::from_utf8_lossy(&target.stdout);
        let mut command = git_command();
        if !signed {
            command.args(["-c", "tag.gpgSign=false"]);
        }
        command.arg("tag");
        if let Some(message) = message {
            command.arg(if signed { "--sign" } else { "--annotate" });
            command.args(["--message", message]);
        }
        let output = command
            .args(["--", name, target.trim()])
            .current_dir(&self.root)
            .output()?;
        checked_output(
            output,
            if signed {
                "create signed tag"
            } else {
                "create tag"
            },
        )
        .map(|_| ())
    }

    pub fn delete_tag(&self, name: &str) -> io::Result<()> {
        if !self.tags()?.iter().any(|tag| tag == name) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "tag is not present in this repository",
            ));
        }
        self.git_output(["tag", "--delete", "--", name])?;
        Ok(())
    }

    pub fn remote_tags(
        &self,
        remote: &str,
        cancellation: &CancellationToken,
    ) -> io::Result<Vec<String>> {
        self.require_remote(remote)?;
        let output = cancellable_output(
            network_git_command()
                .args(["ls-remote", "--tags", "--refs", "--", remote])
                .current_dir(&self.root),
            cancellation,
        )?;
        let output = checked_output(output, "list remote tags")?;
        let mut tags = Vec::new();
        for line in String::from_utf8_lossy(&output.stdout).lines() {
            let Some((_, name)) = line.split_once('\t') else {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "Git returned an invalid remote tag record",
                ));
            };
            let Some(name) = name.strip_prefix("refs/tags/") else {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "Git returned a non-tag reference while listing remote tags",
                ));
            };
            tags.push(name.to_owned());
        }
        tags.sort();
        tags.dedup();
        Ok(tags)
    }

    pub fn push_tag(
        &self,
        remote: &str,
        name: &str,
        cancellation: &CancellationToken,
    ) -> io::Result<()> {
        self.require_remote(remote)?;
        if cancellation.is_cancelled() {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "Git operation cancelled",
            ));
        }
        if !self.tags()?.iter().any(|tag| tag == name) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "tag is not present in this repository",
            ));
        }
        let refspec = format!("refs/tags/{name}:refs/tags/{name}");
        self.push_tag_refspec(remote, &refspec, cancellation)
    }

    pub fn delete_remote_tag(
        &self,
        remote: &str,
        name: &str,
        cancellation: &CancellationToken,
    ) -> io::Result<()> {
        self.require_remote(remote)?;
        self.git_output(["check-ref-format", &format!("refs/tags/{name}")])?;
        self.push_tag_refspec(remote, &format!(":refs/tags/{name}"), cancellation)
    }

    fn push_tag_refspec(
        &self,
        remote: &str,
        refspec: &str,
        cancellation: &CancellationToken,
    ) -> io::Result<()> {
        let output = cancellable_output(
            network_git_command()
                .args(["push", "--no-follow-tags", "--", remote, refspec])
                .current_dir(&self.root),
            cancellation,
        )?;
        checked_output(output, "update remote tag").map(|_| ())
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

    pub fn checkout_remote_tracking_branch(&self, branch: &str) -> io::Result<()> {
        if !branch.starts_with("refs/remotes/")
            || branch.ends_with("/HEAD")
            || !self
                .remote_tracking_branches()?
                .iter()
                .any(|name| name == branch)
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "branch is not a remote-tracking branch in this repository",
            ));
        }

        checked_output(
            git_command()
                .args(["switch", "--detach", "--"])
                .arg(branch)
                .current_dir(&self.root)
                .output()?,
            "checkout remote-tracking branch",
        )
        .map(|_| ())
    }

    pub fn checkout_remote_tracking_branch_as_local(&self, branch: &str) -> io::Result<String> {
        if !branch.starts_with("refs/remotes/")
            || branch.ends_with("/HEAD")
            || !self
                .remote_tracking_branches()?
                .iter()
                .any(|name| name == branch)
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "branch is not a remote-tracking branch in this repository",
            ));
        }
        let local = branch
            .strip_prefix("refs/remotes/")
            .and_then(|branch| branch.split_once('/').map(|(_, name)| name))
            .filter(|name| !name.is_empty())
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "remote-tracking branch has no local branch name",
                )
            })?;
        if self.branches()?.iter().any(|name| name == local) {
            self.switch_branch(local)?;
        } else {
            self.create_and_switch_branch_from(local, Some(branch))?;
        }
        let (remote, remote_branch) = branch
            .strip_prefix("refs/remotes/")
            .and_then(|branch| branch.split_once('/'))
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "remote-tracking branch has no remote name",
                )
            })?;
        checked_output(
            git_command()
                .arg("config")
                .arg(format!("branch.{local}.remote"))
                .arg(remote)
                .current_dir(&self.root)
                .output()?,
            "set tracking branch remote",
        )?;
        checked_output(
            git_command()
                .arg("config")
                .arg(format!("branch.{local}.merge"))
                .arg(format!("refs/heads/{remote_branch}"))
                .current_dir(&self.root)
                .output()?,
            "set tracking branch merge ref",
        )?;
        Ok(local.to_owned())
    }

    pub fn checkout_revision_detached(&self, revision: &str) -> io::Result<()> {
        let revision = revision.trim();
        if revision.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "revision expression must not be empty",
            ));
        }
        checked_output(
            git_command()
                .args(["rev-parse", "--verify", "--quiet", "--end-of-options"])
                .arg(format!("{revision}^{{commit}}"))
                .current_dir(&self.root)
                .output()?,
            "validate checkout revision",
        )?;
        checked_output(
            git_command()
                .args(["switch", "--detach", "--"])
                .arg(revision)
                .current_dir(&self.root)
                .output()?,
            "checkout revision",
        )
        .map(|_| ())
    }

    pub fn create_and_switch_branch(&self, branch: &str) -> io::Result<()> {
        self.create_and_switch_branch_from(branch, None)
    }

    pub fn create_and_switch_branch_from(
        &self,
        branch: &str,
        tracking_start: Option<&str>,
    ) -> io::Result<()> {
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

        let mut command = git_command();
        command.arg("switch").arg(format!("--create={branch}"));
        if let Some(tracking_start) = tracking_start {
            command.arg("--track").arg("--").arg(tracking_start);
        }
        let output = command.current_dir(&self.root).output()?;
        checked_output(output, "create and switch branch").map(|_| ())
    }

    pub fn delete_branch(&self, branch: &str) -> io::Result<()> {
        self.require_local_branch_ref(branch)?;
        let head = self.head_label()?;
        if head == branch {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "cannot delete the currently checked-out branch",
            ));
        }
        let output = git_command()
            .args(["branch", "-d", "--"])
            .arg(branch)
            .current_dir(&self.root)
            .output()?;
        checked_output(output, "delete branch").map(|_| ())
    }

    pub fn reset_hard(&self) -> io::Result<()> {
        if self.merge_in_progress()? {
            return Err(io::Error::other(
                "a merge is in progress; use Abort Merge instead",
            ));
        }
        git_command()
            .args(["rev-parse", "--verify", "--quiet", "HEAD"])
            .current_dir(&self.root)
            .output()
            .and_then(|output| {
                if output.status.success() {
                    Ok(())
                } else {
                    Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "reset requires an existing commit",
                    ))
                }
            })?;
        checked_output(
            git_command()
                .args(["reset", "--hard", "HEAD"])
                .current_dir(&self.root)
                .output()?,
            "reset working tree and index",
        )
        .map(|_| ())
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
        let refs = self.git_output([
            "for-each-ref",
            "--format=%(refname)%09%(HEAD)",
            "refs/heads",
            "refs/remotes",
        ])?;
        let local_ref = format!("refs/heads/{branch}");
        let mut local_branch_is_head = false;
        let mut local_branch_exists = false;
        let mut remote_branch_exists = false;
        for line in String::from_utf8_lossy(&refs.stdout).lines() {
            let (refname, is_head) = line.split_once('\t').ok_or_else(|| {
                io::Error::new(io::ErrorKind::InvalidData, "invalid Git branch reference")
            })?;
            if refname == local_ref {
                local_branch_exists = true;
                local_branch_is_head = is_head == "*";
            } else if refname == branch
                && refname.starts_with("refs/remotes/")
                && !refname.ends_with("/HEAD")
            {
                remote_branch_exists = true;
            }
        }
        if local_branch_is_head {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "cannot merge the current branch into itself",
            ));
        }
        let (target, merge_message) = if local_branch_exists {
            (local_ref, format!("Merge branch '{branch}'"))
        } else if remote_branch_exists {
            (
                branch.to_owned(),
                format!(
                    "Merge remote-tracking branch '{}'",
                    branch.strip_prefix("refs/remotes/").unwrap_or(branch)
                ),
            )
        } else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "branch is not a local or remote-tracking branch in this repository",
            ));
        };

        let output = git_command()
            .args(["merge", "--no-edit", "--message", &merge_message, "--"])
            .arg(target)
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
        Ok(self.snapshot()?.statuses)
    }

    pub fn snapshot_for_gui(&self) -> io::Result<RepositorySnapshot> {
        if !self.trust_modification_time()? {
            let output = git_command()
                .args([
                    "update-index",
                    "-q",
                    "--unmerged",
                    "--ignore-missing",
                    "--refresh",
                ])
                .current_dir(&self.root)
                .output()?;
            if output.status.success() || output.status.code() == Some(1) {
                return self.snapshot();
            }
            return Err(io::Error::other(format!(
                "refresh repository index: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            )));
        }
        self.snapshot()
    }

    pub fn amend_snapshot_for_gui(&self) -> io::Result<RepositorySnapshot> {
        let mut snapshot = self.snapshot_for_gui()?;
        let base = self.amend_base()?;
        let output = self.git_output([
            OsStr::new("diff"),
            OsStr::new("--cached"),
            OsStr::new("--name-status"),
            OsStr::new("-z"),
            OsStr::new("--no-renames"),
            OsStr::new(&base),
            OsStr::new("--"),
        ])?;
        let records = output
            .stdout
            .split(|byte| *byte == 0)
            .filter(|record| !record.is_empty())
            .collect::<Vec<_>>();
        let mut synthetic = HashMap::new();
        for pair in records.chunks(2) {
            if pair.len() != 2 {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "Git returned malformed amend diff status",
                ));
            }
            let index_status = pair[0]
                .first()
                .copied()
                .filter(|byte| byte.is_ascii())
                .map(char::from)
                .ok_or_else(|| {
                    io::Error::new(io::ErrorKind::InvalidData, "Git omitted amend status")
                })?;
            let path = path_from_git_bytes(pair[1])?;
            synthetic.insert(path, index_status);
        }
        let mut merged = HashMap::new();
        for status in snapshot.statuses.drain(..) {
            if status.is_unstaged() || !synthetic.contains_key(&status.path) {
                merged.insert(
                    status.path.clone(),
                    FileStatus {
                        index_status: synthetic
                            .get(&status.path)
                            .copied()
                            .unwrap_or(status.index_status),
                        ..status
                    },
                );
            }
        }
        for (path, index_status) in synthetic {
            merged.entry(path.clone()).or_insert(FileStatus {
                path,
                index_status,
                worktree_status: ' ',
                is_submodule: false,
            });
        }
        snapshot.statuses = merged.into_values().collect();
        snapshot
            .statuses
            .sort_by(|left, right| left.path.cmp(&right.path));
        Ok(snapshot)
    }

    pub fn amend_base(&self) -> io::Result<String> {
        let output = git_command()
            .args(["rev-parse", "--verify", "--quiet", "HEAD^"])
            .current_dir(&self.root)
            .output()?;
        if output.status.success() {
            return Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned());
        }
        let head = git_command()
            .args(["rev-parse", "--verify", "--quiet", "HEAD"])
            .current_dir(&self.root)
            .output()?;
        if !head.status.success() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Amend requires a previous commit.",
            ));
        }
        let output = {
            use std::process::Stdio;
            let mut child = git_command()
                .args(["hash-object", "-t", "tree", "--stdin"])
                .current_dir(&self.root)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()?;
            if let Some(stdin) = child.stdin.take() {
                drop(stdin);
            }
            child.wait_with_output()?
        };
        Ok(
            String::from_utf8_lossy(&checked_output(output, "read empty tree")?.stdout)
                .trim()
                .to_owned(),
        )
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
        let upstream = match upstream {
            Some(upstream) => Some(upstream),
            None => self.configured_upstream(&head)?,
        };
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

    fn configured_upstream(&self, head: &str) -> io::Result<Option<UpstreamStatus>> {
        if head.is_empty() || head.starts_with("HEAD (") {
            return Ok(None);
        }
        let remote_key = format!("branch.{head}.remote");
        let merge_key = format!("branch.{head}.merge");
        let remote = git_config_output(Some(&self.root), &["--get", &remote_key])?;
        if remote.status.code() == Some(1) {
            return Ok(None);
        }
        let merge = git_config_output(Some(&self.root), &["--get", &merge_key])?;
        if merge.status.code() == Some(1) {
            return Ok(None);
        }
        let remote = String::from_utf8_lossy(&checked_output(remote, "read branch remote")?.stdout)
            .trim()
            .to_owned();
        let merge =
            String::from_utf8_lossy(&checked_output(merge, "read branch merge ref")?.stdout)
                .trim()
                .strip_prefix("refs/heads/")
                .unwrap_or("")
                .to_owned();
        if remote.is_empty() || merge.is_empty() {
            return Ok(None);
        }
        let upstream_ref = if remote == "." {
            format!("refs/heads/{merge}")
        } else {
            format!("refs/remotes/{remote}/{merge}")
        };
        let exists = git_command()
            .args(["show-ref", "--verify", "--quiet"])
            .arg(&upstream_ref)
            .current_dir(&self.root)
            .output()?;
        if !exists.status.success() {
            return Ok(Some(UpstreamStatus {
                name: if remote == "." {
                    merge
                } else {
                    format!("{remote}/{merge}")
                },
                ahead: 0,
                behind: 0,
                gone: true,
            }));
        }
        let counts = checked_output(
            git_command()
                .args(["rev-list", "--left-right", "--count"])
                .arg(format!("HEAD...{upstream_ref}"))
                .current_dir(&self.root)
                .output()?,
            "count configured upstream divergence",
        )?;
        let counts = String::from_utf8_lossy(&counts.stdout);
        let mut counts = counts.split_whitespace();
        let ahead = counts
            .next()
            .and_then(|value| value.parse::<usize>().ok())
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "invalid ahead count"))?;
        let behind = counts
            .next()
            .and_then(|value| value.parse::<usize>().ok())
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "invalid behind count"))?;
        Ok(Some(UpstreamStatus {
            name: if remote == "." {
                merge
            } else {
                format!("{remote}/{merge}")
            },
            ahead,
            behind,
            gone: false,
        }))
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
    /// side deleted the file, the resolution deletes it too. Gitlinks are resolved
    /// only in the index, without changing or deleting the nested checkout.
    pub fn resolve_conflict(&self, path: impl AsRef<Path>, side: ConflictSide) -> io::Result<()> {
        self.resolve_conflict_inner(path.as_ref(), side, false)
    }

    /// Resolves only gitlink conflicts, rejecting stale file-type changes without writing.
    pub fn resolve_submodule_conflict(
        &self,
        path: impl AsRef<Path>,
        side: ConflictSide,
    ) -> io::Result<()> {
        self.resolve_conflict_inner(path.as_ref(), side, true)
    }

    fn resolve_conflict_inner(
        &self,
        path: &Path,
        side: ConflictSide,
        index_only: bool,
    ) -> io::Result<()> {
        validate_repo_relative(path)?;
        let stages = self.unmerged_stage_modes(path)?;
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
        let selected = stages.iter().find(|entry| entry.stage == stage);
        if stages.iter().any(|entry| entry.mode == "160000") {
            if stages.iter().any(|entry| entry.mode != "160000") {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "File/submodule type conflicts require manual Git resolution; the index and nested checkout were left unchanged.",
                ));
            }
            // Staging the directory would record its current HEAD, not the chosen side.
            let mut command = git_command();
            command.args(["update-index"]);
            if let Some(selected) = selected {
                command
                    .args(["--add", "--cacheinfo", "160000", &selected.object_id])
                    .arg(path);
            } else {
                command.args(["--force-remove", "--"]).arg(path);
            }
            let output = command.current_dir(&self.root).output()?;
            return checked_output(output, "resolve submodule conflict in the index").map(|_| ());
        }
        if index_only {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "The submodule conflict changed to a file conflict; rescan and review it before resolving. No changes were made.",
            ));
        }
        if selected.is_some() {
            let output = git_command()
                .args(["--literal-pathspecs", "checkout", flag, "--"])
                .arg(path)
                .current_dir(&self.root)
                .output()?;
            checked_output(output, "check out conflict version")?;
            self.git_path_operation("add", path)
        } else {
            let output = git_command()
                .args(["--literal-pathspecs", "rm", "--quiet", "--"])
                .arg(path)
                .current_dir(&self.root)
                .output()?;
            checked_output(output, "resolve conflict by deletion").map(|_| ())
        }
    }

    pub fn conflict_base_contents(&self, path: impl AsRef<Path>) -> io::Result<Option<Vec<u8>>> {
        let path = path.as_ref();
        validate_repo_relative(path)?;
        let stages = self.unmerged_stage_modes(path)?;
        let Some(base) = stages.iter().find(|stage| stage.stage == b'1') else {
            if stages.is_empty() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "file has no unresolved conflict",
                ));
            }
            return Ok(None);
        };
        if base.mode != "100644" && base.mode != "100755" {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "conflict base preview supports regular files only",
            ));
        }
        self.blob_contents(&base.object_id).map(Some)
    }

    /// Runs the configured GUI merge tool for a regular file with ours/theirs stages.
    pub fn run_merge_tool(&self, path: impl AsRef<Path>) -> io::Result<()> {
        let path = path.as_ref();
        validate_repo_relative(path)?;
        if !self.merge_in_progress()? {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "no merge is in progress",
            ));
        }
        let stages = self.unmerged_stage_modes(path)?;
        let ours = stages.iter().find(|stage| stage.stage == b'2');
        let theirs = stages.iter().find(|stage| stage.stage == b'3');
        if stages.iter().any(|stage| stage.mode == "160000") {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "submodule conflicts must be resolved in the nested repository or by choosing ours/theirs; GUI merge tools are not supported",
            ));
        }
        if stages.iter().any(|stage| stage.mode == "120000") {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "symlink conflicts require manual resolution; GUI merge tools are not supported",
            ));
        }
        if ours.is_none() || theirs.is_none() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "deletion/modify conflicts require manual resolution; GUI merge tools need both sides",
            ));
        }
        if !ours.is_some_and(|stage| stage.mode == "100644" || stage.mode == "100755")
            || !theirs.is_some_and(|stage| stage.mode == "100644" || stage.mode == "100755")
            || !self.root.join(path).is_file()
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "configured merge tool supports only existing regular files with both sides present",
            ));
        }
        let output = git_config_output(Some(&self.root), &["--get", "merge.guitool"])?;
        let output = if output.status.code() == Some(1) {
            let fallback = git_config_output(Some(&self.root), &["--get", "merge.tool"])?;
            checked_output(fallback, "read configured merge tool")?
        } else {
            checked_output(output, "read configured GUI merge tool")?
        };
        let tool = String::from_utf8_lossy(&output.stdout).trim().to_owned();
        if tool.is_empty() || tool.starts_with('-') {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "configure merge.guitool or merge.tool before opening the merge tool",
            ));
        }
        let output = git_command()
            .args([
                "--literal-pathspecs",
                "mergetool",
                "--gui",
                "--no-prompt",
                &format!("--tool={tool}"),
                "--",
            ])
            .arg(path)
            .current_dir(&self.root)
            .output()?;
        checked_output(output, "run configured GUI merge tool").map(|_| ())
    }

    fn unmerged_stage_modes(&self, path: &Path) -> io::Result<Vec<UnmergedStage>> {
        let output = git_command()
            .args(["--literal-pathspecs", "ls-files", "--unmerged", "-z", "--"])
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
            let mut fields = record[..tab].split(|byte| *byte == b' ');
            let mode = fields.next().ok_or_else(|| {
                io::Error::new(io::ErrorKind::InvalidData, "invalid conflict stage mode")
            })?;
            let object_id = fields.next().ok_or_else(|| {
                io::Error::new(io::ErrorKind::InvalidData, "invalid conflict object ID")
            })?;
            let stage = fields
                .next()
                .and_then(|stage| stage.first())
                .copied()
                .ok_or_else(|| {
                    io::Error::new(io::ErrorKind::InvalidData, "invalid conflict stage number")
                })?;
            let object_id = std::str::from_utf8(object_id)
                .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
            if !is_full_object_id(object_id) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "invalid conflict object ID",
                ));
            }
            stages.push(UnmergedStage {
                mode: String::from_utf8_lossy(mode).into_owned(),
                object_id: object_id.to_owned(),
                stage,
            });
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

    pub fn add_remote(&self, name: &str, url: &str) -> io::Result<()> {
        if name.trim().is_empty() || url.trim().is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "remote requires a name and a URL or local path",
            ));
        }
        self.git_output(["remote", "add", "--", name, url])?;
        Ok(())
    }

    pub fn remove_remote(&self, name: &str) -> io::Result<()> {
        self.require_remote(name)?;
        self.git_output(["remote", "remove", "--", name])?;
        Ok(())
    }

    pub fn delete_remote_branches(
        &self,
        remote: &str,
        branches: &[String],
        cancellation: &CancellationToken,
    ) -> io::Result<()> {
        self.delete_remote_branches_with_policy(remote, branches, None, cancellation)
    }

    pub fn delete_remote_branches_with_policy(
        &self,
        remote: &str,
        branches: &[String],
        merged_into: Option<&str>,
        cancellation: &CancellationToken,
    ) -> io::Result<()> {
        self.require_remote(remote)?;
        if branches.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "select at least one remote branch",
            ));
        }
        let remote_prefix = format!("refs/remotes/{remote}/");
        let known_remote_branches = self.remote_tracking_branches()?;
        for branch in branches {
            if !branch.starts_with(&remote_prefix)
                || branch.ends_with("/HEAD")
                || !known_remote_branches.iter().any(|known| known == branch)
            {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("'{branch}' is not a branch of remote '{remote}'"),
                ));
            }
        }
        if let Some(target) = merged_into {
            let target_ref = self.require_local_branch_ref(target)?;
            let mut not_merged = Vec::new();
            for branch in branches {
                if cancellation.is_cancelled() {
                    return Err(io::Error::new(
                        io::ErrorKind::Interrupted,
                        "Git operation cancelled",
                    ));
                }
                let output = git_command()
                    .args(["merge-base", "--is-ancestor"])
                    .arg(branch)
                    .arg(&target_ref)
                    .current_dir(&self.root)
                    .output()?;
                match output.status.code() {
                    Some(0) => {}
                    Some(1) => not_merged.push(
                        branch
                            .strip_prefix(&remote_prefix)
                            .unwrap_or(branch)
                            .to_owned(),
                    ),
                    _ => {
                        return Err(io::Error::other(format!(
                            "could not check whether remote branches are merged; fetch the remote and try again: {}",
                            String::from_utf8_lossy(&output.stderr).trim()
                        )));
                    }
                }
            }
            if !not_merged.is_empty() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!(
                        "remote branch deletion refused: {} not merged into '{target}': {}",
                        if not_merged.len() == 1 {
                            "branch is"
                        } else {
                            "branches are"
                        },
                        not_merged.join(", ")
                    ),
                ));
            }
        }
        let mut command = network_git_command();
        command.arg("push").arg("--").arg(remote);
        for branch in branches {
            let short = branch.strip_prefix(&remote_prefix).ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("'{branch}' is not a branch of remote '{remote}'"),
                )
            })?;
            command.arg(format!(":refs/heads/{short}"));
        }
        command.current_dir(&self.root);
        let output = cancellable_output(&mut command, cancellation)?;
        checked_output(output, "delete remote branches").map(|_| ())
    }

    fn require_local_branch_ref(&self, branch: &str) -> io::Result<String> {
        let output = git_command()
            .args(["check-ref-format", "--branch"])
            .arg(branch)
            .current_dir(&self.root)
            .output()?;
        checked_output(output, "validate merged-into branch")?;
        let reference = format!("refs/heads/{branch}");
        let output = git_command()
            .args(["rev-parse", "--verify", "--quiet"])
            .arg(&reference)
            .current_dir(&self.root)
            .output()?;
        if !output.status.success() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("local branch '{branch}' does not exist"),
            ));
        }
        Ok(reference)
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
        self.fetch_cancellable(remote, prune, &CancellationToken::default())
    }

    pub fn fetch_cancellable(
        &self,
        remote: &str,
        prune: bool,
        cancellation: &CancellationToken,
    ) -> io::Result<()> {
        self.require_remote(remote)?;
        let mut command = network_git_command();
        command.arg("fetch");
        if prune {
            command.arg("--prune");
        }
        command.arg("--").arg(remote).current_dir(&self.root);
        let output = cancellable_output(&mut command, cancellation)?;
        checked_output(output, "fetch").map(|_| ())
    }

    /// Fetches and merges the upstream branch only when that is a fast-forward.
    pub fn pull_fast_forward(&self) -> io::Result<()> {
        self.pull_fast_forward_cancellable(&CancellationToken::default())
    }

    pub fn pull_fast_forward_cancellable(
        &self,
        cancellation: &CancellationToken,
    ) -> io::Result<()> {
        if cancellation.is_cancelled() {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "Git operation cancelled",
            ));
        }
        let snapshot = self.snapshot()?;
        let upstream = snapshot.upstream.ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "current branch has no configured upstream",
            )
        })?;
        if upstream.gone {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("upstream '{}' no longer exists", upstream.name),
            ));
        }
        let mut command = network_git_command();
        command
            .args(["pull", "--ff-only", "--no-rebase"])
            .current_dir(&self.root);
        let output = cancellable_output(&mut command, cancellation)?;
        checked_output(output, "pull").map(|_| ())
    }

    /// Pushes the current branch to the branch of the same name on `remote` and returns
    /// the branch name.
    pub fn push_current_branch(&self, remote: &str, set_upstream: bool) -> io::Result<String> {
        self.push_current_branch_cancellable(remote, set_upstream, &CancellationToken::default())
    }

    pub fn push_current_branch_cancellable(
        &self,
        remote: &str,
        set_upstream: bool,
        cancellation: &CancellationToken,
    ) -> io::Result<String> {
        self.push_current_branch_with_options_cancellable(remote, set_upstream, false, cancellation)
    }

    pub fn push_current_branch_with_options_cancellable(
        &self,
        remote: &str,
        set_upstream: bool,
        force_with_lease: bool,
        cancellation: &CancellationToken,
    ) -> io::Result<String> {
        self.require_remote(remote)?;
        if cancellation.is_cancelled() {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "Git operation cancelled",
            ));
        }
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
        if force_with_lease {
            self.fetch_cancellable(remote, false, cancellation)?;
        }
        let mut command = network_git_command();
        command.arg("push");
        if set_upstream {
            command.arg("--set-upstream");
        }
        if force_with_lease {
            command.arg("--force-with-lease");
        }
        command.args(["--", remote, "HEAD"]).current_dir(&self.root);
        let output = cancellable_output(&mut command, cancellation)?;
        checked_output(output, "push").map(|_| branch)
    }

    pub fn push_branches_cancellable(
        &self,
        destination: &str,
        branches: &[String],
        thin: bool,
        tags: bool,
        force_with_lease: bool,
        cancellation: &CancellationToken,
    ) -> io::Result<()> {
        let destination = destination.trim();
        if destination.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "push destination cannot be empty",
            ));
        }
        if branches.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "select at least one branch to push",
            ));
        }
        if cancellation.is_cancelled() {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "Git operation cancelled",
            ));
        }
        for branch in branches {
            self.require_local_branch_ref(branch)?;
        }
        if force_with_lease && self.remotes()?.iter().any(|remote| remote == destination) {
            self.fetch_cancellable(destination, false, cancellation)?;
        }
        let mut command = network_git_command();
        command.arg("push");
        if thin {
            command.arg("--thin");
        }
        if tags {
            command.arg("--tags");
        }
        if force_with_lease {
            command.arg("--force-with-lease");
        }
        command.arg("--").arg(destination);
        for branch in branches {
            command.arg(format!("refs/heads/{branch}:refs/heads/{branch}"));
        }
        command.current_dir(&self.root);
        checked_output(
            cancellable_output(&mut command, cancellation)?,
            "push branches",
        )
        .map(|_| ())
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
        self.diff_with_encoding(path, staged, options, None)
    }

    pub fn diff_with_encoding(
        &self,
        path: impl AsRef<Path>,
        staged: bool,
        options: DiffOptions,
        encoding_override: Option<&str>,
    ) -> io::Result<String> {
        let path = path.as_ref();
        validate_repo_relative(path)?;
        let textconv = self.textconv_enabled()?;
        let (_, encoding) = self.text_details(path, encoding_override)?;
        let bytes = self.file_diff_bytes(path, staged, options, textconv)?;
        decode_file_diff_output(bytes, encoding)
    }

    pub fn amend_diff_with_encoding(
        &self,
        path: impl AsRef<Path>,
        options: DiffOptions,
        encoding_override: Option<&str>,
    ) -> io::Result<String> {
        let path = path.as_ref();
        validate_repo_relative(path)?;
        let base = self.amend_base()?;
        let textconv = self.textconv_enabled()?;
        let (_, encoding) = self.text_details(path, encoding_override)?;
        let mut command = git_command();
        command
            .args([
                "--literal-pathspecs",
                "--no-pager",
                "diff",
                "--no-ext-diff",
                "--no-color",
                "--submodule=log",
            ])
            .current_dir(&self.root);
        command.arg(if textconv {
            "--textconv"
        } else {
            "--no-textconv"
        });
        command.arg(if options.whole_file {
            "--unified=999999999".to_owned()
        } else {
            format!("--unified={}", options.context_lines.min(20))
        });
        command.args(self.diff_option_args()?);
        if options.ignore_whitespace {
            command.arg("--ignore-all-space");
        }
        command.arg("--cached").arg(base).arg("--").arg(path);
        decode_file_diff_output(
            checked_output(command.output()?, "read amend diff")?.stdout,
            encoding,
        )
    }

    fn raw_file_diff(&self, path: &Path, staged: bool, options: DiffOptions) -> io::Result<String> {
        decode_diff_output(self.file_diff_bytes(path, staged, options, false)?)
    }

    fn file_diff_bytes(
        &self,
        path: &Path,
        staged: bool,
        options: DiffOptions,
        textconv: bool,
    ) -> io::Result<Vec<u8>> {
        let mut command = git_command();
        command
            .args([
                "--literal-pathspecs",
                "--no-pager",
                "diff",
                "--no-ext-diff",
                "--no-color",
                "--submodule=log",
            ])
            .current_dir(&self.root);
        command.arg(if textconv {
            "--textconv"
        } else {
            "--no-textconv"
        });
        command.arg(if options.whole_file {
            "--unified=999999999".to_owned()
        } else {
            format!("--unified={}", options.context_lines.min(20))
        });
        command.args(self.diff_option_args()?);
        if options.ignore_whitespace {
            command.arg("--ignore-all-space");
        }
        if staged {
            command.arg("--cached");
        }
        let output = command.arg("--").arg(path).output()?;
        let output = checked_output(output, "read diff")?;
        Ok(output.stdout)
    }

    pub fn diff_encoding(&self, path: impl AsRef<Path>) -> io::Result<&'static str> {
        self.diff_encoding_with_override(path, None)
    }

    pub fn diff_encoding_with_override(
        &self,
        path: impl AsRef<Path>,
        encoding_override: Option<&str>,
    ) -> io::Result<&'static str> {
        Ok(self.diff_text_details(path, encoding_override)?.1)
    }

    /// Whether `path` is shown through a textconv filter, and the name of the
    /// encoding its diff is decoded with, read with a single attribute lookup.
    pub fn diff_text_details(
        &self,
        path: impl AsRef<Path>,
        encoding_override: Option<&str>,
    ) -> io::Result<(bool, &'static str)> {
        let path = path.as_ref();
        validate_repo_relative(path)?;
        let (uses_textconv, encoding) = self.text_details(path, encoding_override)?;
        Ok((uses_textconv, encoding.name()))
    }

    fn text_details(
        &self,
        path: &Path,
        encoding_override: Option<&str>,
    ) -> io::Result<(bool, &'static Encoding)> {
        let textconv = self.textconv_enabled()?;
        let mut attributes = Vec::new();
        if textconv {
            attributes.push("diff");
        }
        if encoding_override.is_none() {
            attributes.push("encoding");
        }
        let mut values = if attributes.is_empty() {
            Vec::new()
        } else {
            self.git_attributes(path, &attributes)?
        }
        .into_iter();
        if textconv && self.diff_driver_has_textconv(&values.next().unwrap_or_default())? {
            return Ok((true, UTF_8));
        }
        let encoding = match encoding_override {
            Some(label) => Self::encoding_from_label(label)?,
            None => self.encoding_for_attribute(values.next().unwrap_or_default())?,
        };
        Ok((false, encoding))
    }

    fn encoding_for_attribute(&self, attribute: String) -> io::Result<&'static Encoding> {
        let label = if matches!(attribute.as_str(), "" | "set" | "unset" | "unspecified") {
            let output = git_config_output(Some(&self.root), &["--null", "--get", "gui.encoding"])?;
            if output.status.code() == Some(1) {
                return Ok(UTF_8);
            }
            let output = checked_output(output, "read gui.encoding")?;
            let value = output.stdout.strip_suffix(b"\0").ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    "Git returned a malformed gui.encoding value",
                )
            })?;
            std::str::from_utf8(value)
                .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?
                .to_owned()
        } else {
            attribute
        };
        if label.trim().is_empty() {
            return Ok(UTF_8);
        }
        Self::encoding_from_label(&label)
    }

    fn encoding_from_label(label: &str) -> io::Result<&'static Encoding> {
        let label = label.trim();
        if label.eq_ignore_ascii_case("ascii")
            || label.eq_ignore_ascii_case("us-ascii")
            || label.eq_ignore_ascii_case("ansi_x3.4-1968")
        {
            return Ok(UTF_8);
        }
        let encoding = Encoding::for_label_no_replacement(label.as_bytes()).ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidInput, format!("Unsupported diff encoding '{label}'; choose UTF-8 or an ASCII-compatible legacy encoding."))
        })?;
        if !encoding.is_ascii_compatible() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!(
                    "Diff encoding '{}' is not ASCII-compatible; use a UTF-8 textconv converter instead.",
                    encoding.name()
                ),
            ));
        }
        Ok(encoding)
    }

    fn git_attribute(&self, path: &Path, attribute: &str) -> io::Result<String> {
        Ok(self.git_attributes(path, &[attribute])?.remove(0))
    }

    fn git_attributes(&self, path: &Path, attributes: &[&str]) -> io::Result<Vec<String>> {
        let output = git_command()
            .args(["check-attr", "-z"])
            .args(attributes)
            .arg("--")
            .arg(path)
            .current_dir(&self.root)
            .output()?;
        let output = checked_output(output, "read file attribute")?;
        let fields: Vec<_> = output.stdout.split(|byte| *byte == 0).collect();
        let malformed = || {
            io::Error::new(
                io::ErrorKind::InvalidData,
                "Git returned a malformed file attribute",
            )
        };
        if fields.len() != attributes.len() * 3 + 1 || !fields[attributes.len() * 3].is_empty() {
            return Err(malformed());
        }
        attributes
            .iter()
            .zip(fields.chunks_exact(3))
            .map(|(attribute, field)| {
                if field[1] != attribute.as_bytes() {
                    return Err(malformed());
                }
                std::str::from_utf8(field[2])
                    .map(str::to_owned)
                    .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
            })
            .collect()
    }

    pub fn diff_uses_textconv(&self, path: impl AsRef<Path>) -> io::Result<bool> {
        let path = path.as_ref();
        validate_repo_relative(path)?;
        if !self.textconv_enabled()? {
            return Ok(false);
        }
        let driver = self.git_attribute(path, "diff")?;
        self.diff_driver_has_textconv(&driver)
    }

    fn diff_driver_has_textconv(&self, driver: &str) -> io::Result<bool> {
        if driver.is_empty() {
            return Ok(false);
        }
        // Git prints special attribute states and identically named drivers alike.
        // A matching converter must conservatively disable partial edits in either case.
        let output = git_config_output(
            Some(&self.root),
            &["--null", "--get", &format!("diff.{driver}.textconv")],
        )?;
        if output.status.code() == Some(1) {
            return Ok(false);
        }
        let output = checked_output(output, "read textconv driver")?;
        let command = output.stdout.strip_suffix(b"\0").ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                "Git returned a malformed textconv command",
            )
        })?;
        Ok(!command.is_empty())
    }

    fn textconv_enabled(&self) -> io::Result<bool> {
        let output =
            git_config_output(Some(&self.root), &["--type=bool", "--get", "gui.textconv"])?;
        if output.status.code() == Some(1) {
            return Ok(true);
        }
        let output = checked_output(output, "read gui.textconv")?;
        match output.stdout.as_slice() {
            b"true\n" => Ok(true),
            b"false\n" => Ok(false),
            _ => Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Git returned an invalid gui.textconv boolean",
            )),
        }
    }

    pub fn apply_diff_hunk(
        &self,
        path: impl AsRef<Path>,
        hunk_index: usize,
        unstage: bool,
    ) -> io::Result<()> {
        self.apply_diff_hunk_with_options(path, hunk_index, unstage, DiffOptions::default())
    }

    pub fn apply_diff_hunk_with_options(
        &self,
        path: impl AsRef<Path>,
        hunk_index: usize,
        unstage: bool,
        options: DiffOptions,
    ) -> io::Result<()> {
        let path = path.as_ref();
        validate_repo_relative(path)?;
        let status = self.partial_file_status(path)?;
        let is_untracked = !unstage
            && status
                .as_ref()
                .is_some_and(|status| status.index_status == '?');
        let diff = if is_untracked {
            self.raw_untracked_diff(path, options)?
        } else {
            self.raw_file_diff(path, unstage, options)?
        };
        let patch = diff_hunk_patch(&diff, hunk_index)?;
        self.apply_diff_hunk_patch_with_options(path, hunk_index, unstage, options, &patch)
    }

    pub fn apply_diff_hunk_patch_with_options(
        &self,
        path: impl AsRef<Path>,
        hunk_index: usize,
        unstage: bool,
        options: DiffOptions,
        expected_patch: &str,
    ) -> io::Result<()> {
        let path = path.as_ref();
        validate_repo_relative(path)?;
        let status = self.partial_file_status(path)?;
        let remove_empty_added_file = unstage
            && status
                .as_ref()
                .is_some_and(|status| status.index_status == 'A');
        let is_untracked = !unstage
            && status
                .as_ref()
                .is_some_and(|status| status.index_status == '?');
        let diff = if is_untracked {
            self.raw_untracked_diff(path, options)?
        } else {
            self.raw_file_diff(path, unstage, options)?
        };
        let current_patch = diff_hunk_patch(&diff, hunk_index)?;
        if current_patch != expected_patch {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "selected hunk changed; refresh the diff and try again",
            ));
        }
        let mut patch = current_patch;
        if remove_empty_added_file {
            patch = patch_for_added_file_reverse(&patch)?;
        }
        let mut command = git_command();
        command.args(["apply", "--cached"]);
        if options.context_lines == 0 {
            command.arg("--unidiff-zero");
        }
        if options.ignore_whitespace {
            command.arg("--ignore-whitespace");
        }
        command.current_dir(&self.root).stdin(Stdio::piped());
        if unstage {
            command.arg("--reverse");
        }
        let mut child = command.spawn()?;
        child
            .stdin
            .take()
            .ok_or_else(|| io::Error::other("could not open git apply input"))?
            .write_all(patch.as_bytes())?;
        checked_output(child.wait_with_output()?, "apply diff hunk to index")?;
        self.remove_empty_added_index_file(path, remove_empty_added_file)
    }

    pub fn apply_diff_line(
        &self,
        path: impl AsRef<Path>,
        change_index: usize,
        expected_line: &str,
        unstage: bool,
    ) -> io::Result<()> {
        self.apply_diff_line_with_options(
            path,
            change_index,
            expected_line,
            unstage,
            DiffOptions::default(),
        )
    }

    pub fn apply_diff_line_with_options(
        &self,
        path: impl AsRef<Path>,
        change_index: usize,
        expected_line: &str,
        unstage: bool,
        options: DiffOptions,
    ) -> io::Result<()> {
        let path = path.as_ref();
        validate_repo_relative(path)?;
        let status = self.partial_file_status(path)?;
        let remove_empty_added_file = unstage
            && status
                .as_ref()
                .is_some_and(|status| status.index_status == 'A');
        let is_untracked = status
            .as_ref()
            .is_some_and(|status| status.index_status == '?');
        let diff = self.zero_context_diff(path, unstage, is_untracked, options)?;
        let mut patch = patch_for_change_line(&diff, change_index, unstage)?;
        if remove_empty_added_file {
            patch = patch_for_added_file_reverse(&patch)?;
        }
        if patch.lines().rev().find(|line| !line.starts_with("\\ ")) != Some(expected_line) {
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
        if options.ignore_whitespace {
            command.arg("--ignore-whitespace");
        }
        if unstage {
            command.arg("--reverse");
        }
        let mut child = command.spawn()?;
        child
            .stdin
            .take()
            .ok_or_else(|| io::Error::other("could not open git apply input"))?
            .write_all(patch.as_bytes())?;
        checked_output(child.wait_with_output()?, "apply diff line to index")?;
        self.remove_empty_added_index_file(path, remove_empty_added_file)
    }

    pub fn apply_diff_lines_with_options(
        &self,
        path: impl AsRef<Path>,
        changes: &[(usize, String)],
        unstage: bool,
        options: DiffOptions,
    ) -> io::Result<()> {
        let path = path.as_ref();
        validate_repo_relative(path)?;
        if changes.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "no changed lines were selected",
            ));
        }
        let status = self.partial_file_status(path)?;
        let remove_empty_added_file = unstage
            && status
                .as_ref()
                .is_some_and(|status| status.index_status == 'A');
        let is_untracked = !unstage
            && status
                .as_ref()
                .is_some_and(|status| status.index_status == '?');
        let diff = if is_untracked {
            self.zero_context_diff(path, false, true, options)?
        } else {
            self.zero_context_diff(path, unstage, false, options)?
        };
        let mut changes: Vec<_> = changes
            .iter()
            .map(|(index, line)| (*index, line.as_str()))
            .collect();
        changes.sort_unstable_by(|left, right| right.0.cmp(&left.0));
        let mut patches = Vec::with_capacity(changes.len());
        for (position, (change_index, expected_line)) in changes.iter().copied().enumerate() {
            if position > 0 && changes[position - 1].0 == change_index {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "a changed line was selected more than once",
                ));
            }
            let mut patch = patch_for_change_line(&diff, change_index, unstage)?;
            if remove_empty_added_file {
                patch = patch_for_added_file_reverse(&patch)?;
            }
            if patch.lines().rev().find(|line| !line.starts_with("\\ ")) != Some(expected_line) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "selected line changed; refresh the diff and try again",
                ));
            }
            patches.push(patch);
        }

        let index = self.git_dir.join("index");
        let temporary_index = self.git_dir.join(format!(
            "git-gui-rust-index-{}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos(),
            TEMPORARY_FILE_SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        let _temporary_file = TemporaryFile::new(temporary_index.clone());
        if index.exists() {
            fs::copy(&index, &temporary_index)?;
        }
        let original_entries = index_entry_records(self, None)?;
        (|| {
            for patch in patches {
                let mut command = git_command();
                command
                    .env("GIT_INDEX_FILE", &temporary_index)
                    .args(["apply", "--cached", "--unidiff-zero"])
                    .current_dir(&self.root)
                    .stdin(Stdio::piped());
                if options.ignore_whitespace {
                    command.arg("--ignore-whitespace");
                }
                if unstage {
                    command.arg("--reverse");
                }
                let mut child = command.spawn()?;
                child
                    .stdin
                    .take()
                    .ok_or_else(|| io::Error::other("could not open git apply input"))?
                    .write_all(patch.as_bytes())?;
                checked_output(child.wait_with_output()?, "apply diff line to index")?;
            }
            if remove_empty_added_file {
                let mut object = OsString::from(":");
                object.push(path.as_os_str());
                let output = git_command()
                    .env("GIT_INDEX_FILE", &temporary_index)
                    .arg("--literal-pathspecs")
                    .arg("show")
                    .arg(object)
                    .current_dir(&self.root)
                    .output()?;
                let output = checked_output(output, "inspect staged file")?;
                if output.stdout.is_empty() {
                    checked_output(
                        git_command()
                            .env("GIT_INDEX_FILE", &temporary_index)
                            .args(["--literal-pathspecs", "rm", "--cached", "--force", "--"])
                            .arg(path)
                            .current_dir(&self.root)
                            .output()?,
                        "remove empty staged file",
                    )?;
                }
            }
            let updated_entries = index_entry_records(self, Some(&temporary_index))?;
            apply_index_entry_delta(self, &original_entries, &updated_entries)
        })()
    }

    pub fn revert_diff_line(
        &self,
        path: impl AsRef<Path>,
        change_index: usize,
        expected_line: &str,
    ) -> io::Result<()> {
        self.revert_diff_line_with_options(
            path,
            change_index,
            expected_line,
            DiffOptions::default(),
        )
    }

    pub fn revert_diff_line_with_options(
        &self,
        path: impl AsRef<Path>,
        change_index: usize,
        expected_line: &str,
        options: DiffOptions,
    ) -> io::Result<()> {
        self.revert_diff_line_with_undo(path, change_index, expected_line, options)
            .map(|_| ())
    }

    pub fn revert_diff_line_with_undo(
        &self,
        path: impl AsRef<Path>,
        change_index: usize,
        expected_line: &str,
        options: DiffOptions,
    ) -> io::Result<RevertUndo> {
        self.revert_diff_lines_with_undo(path, &[(change_index, expected_line.to_owned())], options)
    }

    pub fn revert_diff_lines_with_undo(
        &self,
        path: impl AsRef<Path>,
        changes: &[(usize, String)],
        options: DiffOptions,
    ) -> io::Result<RevertUndo> {
        let path = path.as_ref();
        validate_repo_relative(path)?;
        if changes.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "no changed lines were selected",
            ));
        }
        let is_untracked = self
            .partial_file_status(path)?
            .is_some_and(|status| status.index_status == '?');
        let diff = self.zero_context_diff(path, false, is_untracked, options)?;

        let mut patches = Vec::with_capacity(changes.len());
        let mut selected = changes.to_vec();
        selected.sort_unstable_by(|left, right| right.0.cmp(&left.0));
        for (position, (change_index, expected_line)) in selected.iter().enumerate() {
            if position > 0 && selected[position - 1].0 == *change_index {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "a changed line was selected more than once",
                ));
            }
            let mut patch = patch_for_change_line(&diff, *change_index, true)?;
            if patch.lines().rev().find(|line| !line.starts_with("\\ ")) != Some(expected_line) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "selected line changed; refresh the diff and try again",
                ));
            }
            if is_untracked {
                patch = patch_for_added_file_reverse(&patch)?;
            }
            patches.push(patch);
        }

        self.revert_patches_with_undo(path, patches, options.ignore_whitespace)
    }

    pub fn revert_diff_hunk_with_undo(
        &self,
        path: impl AsRef<Path>,
        hunk_index: usize,
        expected_patch: &str,
        options: DiffOptions,
    ) -> io::Result<RevertUndo> {
        let path = path.as_ref();
        validate_repo_relative(path)?;
        let is_untracked = self
            .partial_file_status(path)?
            .is_some_and(|status| status.index_status == '?');
        let diff = if is_untracked {
            self.raw_untracked_diff(path, options)?
        } else {
            self.raw_file_diff(path, false, options)?
        };
        let patch = diff_hunk_patch(&diff, hunk_index)?;
        if patch != expected_patch {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "selected hunk changed; refresh the diff and try again",
            ));
        }
        self.revert_patches_with_undo(
            path,
            vec![if is_untracked {
                patch_for_added_file_reverse(&patch)?
            } else {
                patch
            }],
            options.ignore_whitespace,
        )
    }

    fn revert_patches_with_undo(
        &self,
        path: &Path,
        patches: Vec<String>,
        ignore_whitespace: bool,
    ) -> io::Result<RevertUndo> {
        let repository = std::fs::canonicalize(&self.root)?;
        let absolute_path = self.root.join(path);
        let before = RevertFileState::read(&absolute_path)?;
        for patch in &patches {
            if let Err(error) = self.apply_revert_patch(patch, true, ignore_whitespace) {
                if let Err(rollback) = before.restore(&absolute_path) {
                    return Err(io::Error::new(
                        error.kind(),
                        format!(
                            "Revert failed ({error}); rolling back the selected lines also failed: {rollback}"
                        ),
                    ));
                }
                return Err(error);
            }
        }
        let after = RevertFileState::read(&absolute_path).map_err(|error| {
            io::Error::new(
                error.kind(),
                format!("Changes reverted, but their undo state could not be saved: {error}"),
            )
        })?;
        Ok(RevertUndo {
            repository,
            path: path.to_path_buf(),
            patches,
            after,
        })
    }

    fn apply_revert_patch(
        &self,
        patch: &str,
        reverse: bool,
        ignore_whitespace: bool,
    ) -> io::Result<()> {
        let mut command = git_command();
        command.args(["apply", "--unidiff-zero"]);
        if reverse {
            command.arg("--reverse");
        }
        if ignore_whitespace {
            command.arg("--ignore-whitespace");
        }
        let mut child = command
            .current_dir(&self.root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        child
            .stdin
            .take()
            .ok_or_else(|| io::Error::other("could not open git apply input"))?
            .write_all(patch.as_bytes())?;
        checked_output(child.wait_with_output()?, "apply reverted diff changes").map(|_| ())
    }

    pub fn undo_revert(&self, undo: &RevertUndo) -> io::Result<()> {
        if std::fs::canonicalize(&self.root)? != undo.repository {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "this revert belongs to another repository",
            ));
        }
        // Zero-context patches are ambiguous after later edits, so require the saved postimage.
        if RevertFileState::read(&self.root.join(&undo.path))? != undo.after {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "file changed since the revert; undo was not applied",
            ));
        }
        for patch in undo.patches.iter().rev() {
            if let Err(error) = self.apply_revert_patch(patch, false, false) {
                if let Err(rollback) = undo.after.restore(&self.root.join(&undo.path)) {
                    return Err(io::Error::new(
                        error.kind(),
                        format!(
                            "Undo failed ({error}); restoring the reverted file state also failed: {rollback}"
                        ),
                    ));
                }
                return Err(error);
            }
        }
        Ok(())
    }

    pub fn untracked_diff(&self, path: impl AsRef<Path>) -> io::Result<String> {
        self.untracked_diff_with_options(path, DiffOptions::default())
    }

    pub fn untracked_diff_with_options(
        &self,
        path: impl AsRef<Path>,
        options: DiffOptions,
    ) -> io::Result<String> {
        self.untracked_diff_with_encoding(path, options, None)
    }

    pub fn untracked_diff_with_encoding(
        &self,
        path: impl AsRef<Path>,
        options: DiffOptions,
        encoding_override: Option<&str>,
    ) -> io::Result<String> {
        let path = path.as_ref();
        validate_repo_relative(path)?;
        let textconv = self.textconv_enabled()?;
        let (_, encoding) = self.text_details(path, encoding_override)?;
        let bytes = self.untracked_diff_bytes(path, options, textconv)?;
        decode_file_diff_output(bytes, encoding)
    }

    fn raw_untracked_diff(&self, path: &Path, options: DiffOptions) -> io::Result<String> {
        decode_diff_output(self.untracked_diff_bytes(path, options, false)?)
    }

    fn untracked_diff_bytes(
        &self,
        path: &Path,
        options: DiffOptions,
        textconv: bool,
    ) -> io::Result<Vec<u8>> {
        let mut command = git_command();
        command
            .args([
                "--no-pager",
                "diff",
                "--no-index",
                "--no-ext-diff",
                "--no-color",
            ])
            .arg(if options.whole_file {
                "--unified=999999999".to_owned()
            } else {
                format!("--unified={}", options.context_lines.min(20))
            });
        command.args(self.diff_option_args()?);
        command.arg(if textconv {
            "--textconv"
        } else {
            "--no-textconv"
        });
        if options.ignore_whitespace {
            command.arg("--ignore-all-space");
        }
        let output = command
            .args(["--", "/dev/null"])
            .arg(path)
            .current_dir(&self.root)
            .output()?;
        let has_diff = output.status.code() == Some(1) && !output.stdout.is_empty();
        if !output.status.success() && !has_diff {
            return Err(io::Error::other(format!(
                "could not read untracked diff: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            )));
        }
        Ok(output.stdout)
    }

    fn diff_option_args(&self) -> io::Result<Vec<String>> {
        let output = git_config_output(Some(&self.root), &["--get", "gui.diffopts"])?;
        if output.status.code() == Some(1) {
            return Ok(Vec::new());
        }
        let output = checked_output(output, "read gui.diffopts")?;
        let raw = String::from_utf8_lossy(&output.stdout);
        let arguments = parse_config_args(raw.trim())?;
        if arguments.iter().any(|argument| argument == "--") {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "gui.diffopts may not contain an argument separator",
            ));
        }
        Ok(arguments)
    }

    pub fn discard_worktree(&self, path: impl AsRef<Path>) -> io::Result<()> {
        validate_repo_relative(path.as_ref())?;
        let tracked = git_command()
            .args(["--literal-pathspecs", "ls-files", "--error-unmatch", "--"])
            .arg(path.as_ref())
            .current_dir(&self.root)
            .output()?
            .status
            .success();
        let output = if tracked {
            git_command()
                .args(["--literal-pathspecs", "restore", "--worktree", "--"])
                .arg(path.as_ref())
                .current_dir(&self.root)
                .output()?
        } else {
            git_command()
                .args(["--literal-pathspecs", "clean", "-f", "--"])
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

    pub fn stage_tracked(&self) -> io::Result<()> {
        let output = git_command()
            .args(["add", "--update"])
            .current_dir(&self.root)
            .output()?;
        checked_output(output, "stage tracked changes").map(|_| ())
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
            if let Some((source, destination)) = self.staged_rename_paths(path.as_ref())? {
                git_command()
                    .args(["--literal-pathspecs", "reset", "--quiet", "HEAD", "--"])
                    .arg(source)
                    .arg(destination)
                    .current_dir(&self.root)
                    .output()?
            } else {
                git_command()
                    .args(["--literal-pathspecs", "reset", "--quiet", "HEAD", "--"])
                    .arg(path.as_ref())
                    .current_dir(&self.root)
                    .output()?
            }
        } else {
            git_command()
                .args(["--literal-pathspecs", "rm", "--cached", "--force", "--"])
                .arg(path.as_ref())
                .current_dir(&self.root)
                .output()?
        };
        checked_output(output, "unstage file").map(|_| ())
    }

    fn staged_rename_paths(&self, path: &Path) -> io::Result<Option<(PathBuf, PathBuf)>> {
        let output = git_command()
            .args([
                "diff",
                "--cached",
                "--name-status",
                "-z",
                "--find-renames",
                "--diff-filter=R",
                "HEAD",
            ])
            .current_dir(&self.root)
            .output()?;
        let output = checked_output(output, "find staged rename")?;
        let fields: Vec<&[u8]> = output.stdout.split(|byte| *byte == 0).collect();
        let mut index = 0;
        while index < fields.len() {
            let status = fields[index];
            index += 1;
            if status.is_empty() {
                continue;
            }
            if !status.starts_with(b"R") || index + 1 >= fields.len() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "malformed staged rename record",
                ));
            }
            let source = path_from_git_bytes(fields[index])?;
            let destination = path_from_git_bytes(fields[index + 1])?;
            index += 2;
            if path == source || path == destination {
                return Ok(Some((source, destination)));
            }
        }
        Ok(None)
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

    pub fn committer_identity(&self) -> io::Result<String> {
        let output = self.git_output(["var", "GIT_COMMITTER_IDENT"])?;
        let ident = String::from_utf8(output.stdout).map_err(|error| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("Git committer identity is not UTF-8: {error}"),
            )
        })?;
        let ident = ident.trim_end_matches(['\r', '\n']);
        let (ident, timezone) = ident.rsplit_once(' ').ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                "Git returned a malformed committer identity",
            )
        })?;
        let (identity, timestamp) = ident.rsplit_once(' ').ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                "Git returned a malformed committer identity",
            )
        })?;
        if identity.is_empty()
            || timestamp.parse::<i64>().is_err()
            || timezone.len() != 5
            || !matches!(timezone.as_bytes()[0], b'+' | b'-')
            || !timezone.as_bytes()[1..].iter().all(u8::is_ascii_digit)
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Git returned a malformed committer identity",
            ));
        }
        Ok(identity.to_owned())
    }

    pub fn commit(&self, message: &str, amend: bool) -> io::Result<String> {
        let message = clean_commit_message(message);
        if message.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "commit message must not be empty",
            ));
        }

        let mut command = git_command();
        command.arg("commit");
        if amend {
            command.arg("--amend");
        }
        let output = command
            .arg("--cleanup=verbatim")
            .arg("-m")
            .arg(&message)
            .current_dir(&self.root)
            .output()?;
        let output = checked_output(output, "commit changes")?;
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
    }

    pub fn spellcheck_commit_message(&self, message: &str) -> io::Result<Vec<SpellCheckIssue>> {
        self.spellcheck_commit_message_with_program(message, OsStr::new("aspell"))
    }

    fn spellcheck_commit_message_with_program(
        &self,
        message: &str,
        program: &OsStr,
    ) -> io::Result<Vec<SpellCheckIssue>> {
        let dictionary = git_config_output(
            Some(&self.root),
            &["--null", "--get", "gui.spellingdictionary"],
        )?;
        let dictionary = if dictionary.status.code() == Some(1) {
            None
        } else {
            let output = checked_output(dictionary, "read spelling dictionary")?;
            let value = output.stdout.strip_suffix(b"\0").ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    "Git returned a malformed spelling dictionary",
                )
            })?;
            Some(
                std::str::from_utf8(value)
                    .map_err(|error| {
                        io::Error::new(
                            io::ErrorKind::InvalidData,
                            format!("spelling dictionary is not UTF-8: {error}"),
                        )
                    })?
                    .to_owned(),
            )
        };
        if dictionary
            .as_deref()
            .is_some_and(|value| value.eq_ignore_ascii_case("none"))
        {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "Spell checking is disabled by gui.spellingdictionary=none.",
            ));
        }

        let mut lines = Vec::new();
        let mut input = b"!\n".to_vec();
        for (index, line) in message.split('\n').enumerate() {
            let line = line.strip_suffix('\r').unwrap_or(line);
            if line.trim().is_empty() || is_signoff_trailer(line) {
                continue;
            }
            lines.push((index + 1, line));
            input.push(b'^');
            input.extend_from_slice(line.as_bytes());
            input.push(b'\n');
        }
        if lines.is_empty() {
            return Ok(Vec::new());
        }

        let mut command = background_command(program);
        command.arg("--encoding=utf-8");
        if let Some(dictionary) = dictionary.filter(|value| !value.trim().is_empty()) {
            command.arg(format!("--master={dictionary}"));
        }
        let mut child = command
            .arg("pipe")
            .current_dir(&self.root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|error| {
                io::Error::new(error.kind(), format!("could not start Aspell: {error}"))
            })?;
        child
            .stdin
            .take()
            .ok_or_else(|| io::Error::other("could not open Aspell input"))?
            .write_all(&input)?;
        let output = child.wait_with_output()?;
        if !output.status.success() {
            return Err(io::Error::other(format!(
                "Aspell failed ({}): {}",
                output.status.code().unwrap_or(-1),
                String::from_utf8_lossy(&output.stderr).trim()
            )));
        }
        parse_aspell_output(&output.stdout, &lines)
    }

    /// Reads a squash message or commit template for a new draft.
    /// Merge messages are provided by `snapshot` instead.
    pub fn prepared_commit_message(&self) -> io::Result<Option<String>> {
        self.prepare_commit_message_inner()
    }

    pub fn prepared_commit_message_after_amend(
        &self,
        saved_draft: &str,
    ) -> io::Result<Option<String>> {
        let hook = self.git_dir.join("hooks").join("prepare-commit-msg");
        if !hook.is_file() {
            return Ok(None);
        }
        let message = self.git_dir.join("PREPARE_COMMIT_MSG");
        fs::write(&message, saved_draft)?;
        let hook_result = git_command()
            .args(["hook", "run", "prepare-commit-msg", "--"])
            .arg(&message)
            .arg("")
            .arg("")
            .current_dir(&self.root)
            .output()
            .and_then(|output| checked_output(output, "run prepare-commit-msg hook"))
            .map_err(|error| {
                io::Error::new(
                    error.kind(),
                    format!("prepare-commit-msg hook failed after leaving amend: {error}"),
                )
            });
        if let Err(error) = hook_result {
            let _ = fs::remove_file(&message);
            return Err(error);
        }
        let updated = fs::read_to_string(&message);
        let cleanup = fs::remove_file(&message);
        let updated = updated?;
        if let Err(error) = cleanup
            && error.kind() != io::ErrorKind::NotFound
        {
            return Err(error);
        }
        if updated == saved_draft {
            Ok(None)
        } else {
            Ok(Some(clean_commit_message(&updated)))
        }
    }

    fn prepare_commit_message_inner(&self) -> io::Result<Option<String>> {
        let squash_path = self.git_dir.join("SQUASH_MSG");
        let message = match std::fs::read_to_string(&squash_path) {
            Ok(message) => message,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                let output = git_config_output(
                    Some(&self.root),
                    &["--null", "--path", "--get", "commit.template"],
                )?;
                if output.status.code() == Some(1) {
                    return Ok(None);
                }
                let output = checked_output(output, "read commit.template")?;
                let path = String::from_utf8(output.stdout).map_err(|error| {
                    io::Error::new(
                        io::ErrorKind::InvalidData,
                        format!("commit.template path is not UTF-8: {error}"),
                    )
                })?;
                let path = path.strip_suffix('\0').ok_or_else(|| {
                    io::Error::new(
                        io::ErrorKind::InvalidData,
                        "Git returned a malformed commit.template path",
                    )
                })?;
                if path.is_empty() {
                    return Ok(None);
                }
                let path = self.root.join(path);
                std::fs::read_to_string(&path).map_err(|error| {
                    io::Error::new(
                        error.kind(),
                        format!("read commit template '{}': {error}", path.display()),
                    )
                })?
            }
            Err(error) => {
                return Err(io::Error::new(
                    error.kind(),
                    format!("read squash message '{}': {error}", squash_path.display()),
                ));
            }
        };
        Ok(Some(
            message
                .trim()
                .lines()
                .map(|line| line.trim_end_matches([' ', '\t', '\r']))
                .collect::<Vec<_>>()
                .join("\n"),
        ))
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
            .args(["--literal-pathspecs", operation])
            .arg("--")
            .arg(path)
            .current_dir(&self.root)
            .output()?;
        checked_output(output, "stage file").map(|_| ())
    }

    fn zero_context_diff(
        &self,
        path: &Path,
        staged: bool,
        is_untracked: bool,
        options: DiffOptions,
    ) -> io::Result<String> {
        if !staged && is_untracked {
            return self.raw_untracked_diff(
                path,
                DiffOptions {
                    context_lines: 0,
                    whole_file: false,
                    ..options
                },
            );
        }
        self.raw_file_diff(
            path,
            staged,
            DiffOptions {
                context_lines: 0,
                whole_file: false,
                ..options
            },
        )
    }

    fn partial_file_status(&self, path: &Path) -> io::Result<Option<FileStatus>> {
        let status = self
            .status()?
            .into_iter()
            .find(|status| status.path == path);
        if status.as_ref().is_some_and(|status| status.is_submodule) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Submodule changes must be staged or unstaged as a whole; open the submodule to edit its contents.",
            ));
        }
        let (uses_textconv, encoding) = self.text_details(path, None)?;
        if uses_textconv {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Text-converted previews cannot be applied as patches; stage or unstage this file as a whole.",
            ));
        }
        if encoding != UTF_8 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!(
                    "{} previews are read-only for partial edits; stage or unstage this file as a whole.",
                    encoding.name()
                ),
            ));
        }
        Ok(status)
    }

    fn remove_empty_added_index_file(&self, path: &Path, was_added: bool) -> io::Result<()> {
        if !was_added
            || !self
                .status()?
                .iter()
                .any(|status| status.path == path && status.index_status == 'A')
        {
            return Ok(());
        }

        let mut object = OsString::from(":");
        object.push(path.as_os_str());
        let output = git_command()
            .arg("--literal-pathspecs")
            .arg("show")
            .arg(object)
            .current_dir(&self.root)
            .output()?;
        let output = checked_output(output, "inspect staged file")?;
        if output.stdout.is_empty() {
            let output = git_command()
                .args(["--literal-pathspecs", "rm", "--cached", "--force", "--"])
                .arg(path)
                .current_dir(&self.root)
                .output()?;
            checked_output(output, "remove empty staged file")?;
        }
        Ok(())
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

fn clean_commit_message(message: &str) -> String {
    let normalized_message = message.replace("\r\n", "\n").replace('\r', "\n");
    let mut cleaned_lines = Vec::new();
    for line in normalized_message.split('\n') {
        let line = line.trim_end_matches(|character| matches!(character, ' ' | '\t'));
        if line.is_empty() {
            if !cleaned_lines.is_empty() && !cleaned_lines.last().is_some_and(String::is_empty) {
                cleaned_lines.push(String::new());
            }
        } else {
            cleaned_lines.push(line.to_owned());
        }
    }
    while cleaned_lines.last().is_some_and(String::is_empty) {
        cleaned_lines.pop();
    }
    cleaned_lines.join("\n")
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

fn decode_file_diff_output(bytes: Vec<u8>, encoding: &'static Encoding) -> io::Result<String> {
    if encoding == UTF_8 {
        return decode_diff_output(bytes);
    }
    let mut result = String::new();
    let mut in_hunk = false;
    for line in bytes.split_inclusive(|byte| *byte == b'\n') {
        if line.starts_with(b"diff --") {
            in_hunk = false;
        }
        if line.starts_with(b"@@") {
            in_hunk = true;
        }
        let content = in_hunk && matches!(line.first(), Some(b'+' | b'-' | b' ' | b'@'));
        let text = if content {
            encoding.decode_without_bom_handling_and_without_replacement(line)
        } else {
            std::str::from_utf8(line).ok().map(std::borrow::Cow::Borrowed)
        }.ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, format!(
            "Git diff contains invalid {} data or non-UTF-8 metadata; preview decoding stopped without replacement characters.",
            encoding.name()
        )))?;
        result.push_str(&text);
    }
    Ok(result)
}

fn is_signoff_trailer(line: &str) -> bool {
    let line = line.to_ascii_lowercase();
    line.split_once("-by:").is_some_and(|(prefix, rest)| {
        !prefix.is_empty()
            && prefix
                .bytes()
                .all(|byte| byte.is_ascii_alphabetic() || byte == b'-')
            && rest.contains('<')
            && rest.contains('@')
            && rest.contains('>')
    })
}

fn parse_aspell_output(
    bytes: &[u8],
    checked_lines: &[(usize, &str)],
) -> io::Result<Vec<SpellCheckIssue>> {
    let output = std::str::from_utf8(bytes).map_err(|error| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("Aspell returned non-UTF-8 output: {error}"),
        )
    })?;
    let mut lines = output.lines();
    let version = lines.next().unwrap_or_default();
    if !version.starts_with("@(#) ") {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("unrecognized Aspell response: {}", version.trim()),
        ));
    }

    let mut issues = Vec::new();
    let mut response = Vec::new();
    let mut checked_index = 0;
    for line in lines.chain(std::iter::once("")) {
        if !line.is_empty() {
            response.push(line);
            continue;
        }
        if let Some(&(line_number, source)) = checked_lines.get(checked_index) {
            for entry in response.drain(..) {
                let (word, character_offset, suggestions) =
                    if let Some(rest) = entry.strip_prefix("& ") {
                        let (header, suggestions) = rest.split_once(':').ok_or_else(|| {
                            io::Error::new(
                                io::ErrorKind::InvalidData,
                                "malformed Aspell suggestion response",
                            )
                        })?;
                        let fields: Vec<_> = header.split_whitespace().collect();
                        if fields.len() != 3 {
                            return Err(io::Error::new(
                                io::ErrorKind::InvalidData,
                                "malformed Aspell word response",
                            ));
                        }
                        let offset = fields[2].parse::<usize>().map_err(|error| {
                            io::Error::new(
                                io::ErrorKind::InvalidData,
                                format!("invalid Aspell character offset: {error}"),
                            )
                        })?;
                        let suggestions = suggestions
                            .split(',')
                            .map(str::trim)
                            .filter(|word| !word.is_empty())
                            .map(str::to_owned)
                            .collect();
                        (fields[0], offset, suggestions)
                    } else if let Some(rest) = entry.strip_prefix("# ") {
                        let fields: Vec<_> = rest.split_whitespace().collect();
                        if fields.len() != 2 {
                            return Err(io::Error::new(
                                io::ErrorKind::InvalidData,
                                "malformed Aspell unknown-word response",
                            ));
                        }
                        let offset = fields[1].parse::<usize>().map_err(|error| {
                            io::Error::new(
                                io::ErrorKind::InvalidData,
                                format!("invalid Aspell character offset: {error}"),
                            )
                        })?;
                        (fields[0], offset, Vec::new())
                    } else {
                        continue;
                    };
                let Some(byte_offset) = source
                    .char_indices()
                    .nth(character_offset.saturating_sub(1))
                    .map(|(index, _)| index)
                else {
                    continue;
                };
                if !source[byte_offset..].starts_with(word) {
                    continue;
                }
                issues.push(SpellCheckIssue {
                    line: line_number,
                    word: word.to_owned(),
                    character_offset,
                    suggestions,
                });
            }
            checked_index += 1;
        } else if !response.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Aspell returned more lines than requested",
            ));
        }
    }
    if checked_index != checked_lines.len() {
        return Err(io::Error::new(
            io::ErrorKind::UnexpectedEof,
            "Aspell returned incomplete spelling results",
        ));
    }
    Ok(issues)
}

fn decode_diff_output(bytes: Vec<u8>) -> io::Result<String> {
    String::from_utf8(bytes).map_err(|_| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            "Git diff output is not valid UTF-8.\n\
             Partial edits require lossless UTF-8.\n\
             Use whole-file staging/unstaging, or configure a textconv\n\
             converter that emits UTF-8 for a readable preview.",
        )
    })
}

/// Extracts one text hunk, including its file header, from a single-file Git diff.
pub fn diff_hunk_patch(diff: &str, hunk_index: usize) -> io::Result<String> {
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

        for (line_index, line) in lines[hunk_start + 1..hunk_end].iter().copied().enumerate() {
            let marker = lines
                .get(hunk_start + line_index + 2)
                .filter(|line| line.starts_with("\\ "))
                .copied()
                .unwrap_or("");
            // git apply places zero-context hunks using the target side of the header.
            if line.starts_with('-') {
                if current_change == change_index {
                    let target = if reverse { new_line } else { old_line };
                    let patch_header =
                        format!("@@ -{target},1 +{},0 @@\n", target.saturating_sub(1));
                    return Ok(format!("{header}{patch_header}{line}{marker}"));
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
                    return Ok(format!("{header}{patch_header}{line}{marker}"));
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

fn patch_for_added_file_reverse(patch: &str) -> io::Result<String> {
    let lines: Vec<&str> = patch.split_inclusive('\n').collect();
    let Some(hunk_start) = lines.iter().position(|line| line.starts_with("@@ ")) else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "added-file patch does not contain a text hunk",
        ));
    };
    let destination = lines[..hunk_start]
        .iter()
        .find_map(|line| line.strip_prefix("+++ "))
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                "added-file patch has no destination path",
            )
        })?;
    let destination = destination.strip_suffix('\n').unwrap_or(destination);
    let destination = destination.strip_suffix('\r').unwrap_or(destination);
    let source = if let Some(path) = destination.strip_prefix("b/") {
        format!("a/{path}")
    } else if let Some(path) = destination.strip_prefix("\"b/") {
        format!("\"a/{path}")
    } else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "added-file patch has an invalid destination path",
        ));
    };

    let mut result = String::new();
    for line in &lines[..hunk_start] {
        let header = line.strip_suffix('\n').unwrap_or(line);
        let header = header.strip_suffix('\r').unwrap_or(header);
        if header.starts_with("new file mode ") || header.starts_with("index ") {
            continue;
        }
        if header.starts_with("--- /dev/null") {
            result.push_str("--- ");
            result.push_str(&source);
            result.push('\n');
        } else {
            result.push_str(line);
        }
    }
    result.push_str(&lines[hunk_start..].concat());
    Ok(result)
}

fn parse_config_args(value: &str) -> io::Result<Vec<String>> {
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
            continue;
        }
        if character == '\\' && quote != Some('\'') {
            escaped = true;
            active = true;
            continue;
        }
        if let Some(expected) = quote {
            if character == expected {
                quote = None;
            } else {
                current.push(character);
            }
            active = true;
            continue;
        }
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
    if escaped {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "gui.diffopts ends with an incomplete escape",
        ));
    }
    if quote.is_some() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "gui.diffopts contains an unterminated quote",
        ));
    }
    if active {
        arguments.push(current);
    }
    Ok(arguments)
}

fn parent_blame_line(diff: &str, target: usize) -> usize {
    let (mut old_next, mut new_next) = (1, 1);
    for (old_start, old_count, new_start, new_count) in diff.lines().filter_map(parse_hunk_ranges) {
        if target < new_start || (new_count == 0 && target == new_start) {
            break;
        }
        if target < new_start + new_count {
            // Added lines have no exact parent location; use the nearest old line.
            return if old_count == 0 {
                old_start + 1
            } else {
                old_start + (target - new_start) * old_count / new_count
            };
        }
        old_next = old_start + old_count.max(1);
        new_next = new_start + new_count.max(1);
    }
    old_next + target.saturating_sub(new_next)
}

fn parse_blame_path(value: &str) -> io::Result<PathBuf> {
    let invalid = || io::Error::new(io::ErrorKind::InvalidData, "invalid Git blame path");
    let bytes = if let Some(quoted) = value.strip_prefix('"') {
        let quoted = quoted.strip_suffix('"').ok_or_else(invalid)?;
        let mut bytes = Vec::new();
        let mut source = quoted.bytes();
        while let Some(byte) = source.next() {
            if byte != b'\\' {
                bytes.push(byte);
                continue;
            }
            let escaped = source.next().ok_or_else(invalid)?;
            bytes.push(match escaped {
                b'a' => 7,
                b'b' => 8,
                b't' => b'\t',
                b'n' => b'\n',
                b'v' => 11,
                b'f' => 12,
                b'r' => b'\r',
                b'\\' | b'"' => escaped,
                b'0'..=b'3' => {
                    let second = source
                        .next()
                        .filter(|b| matches!(b, b'0'..=b'7'))
                        .ok_or_else(invalid)?;
                    let third = source
                        .next()
                        .filter(|b| matches!(b, b'0'..=b'7'))
                        .ok_or_else(invalid)?;
                    (escaped - b'0') * 64 + (second - b'0') * 8 + (third - b'0')
                }
                _ => return Err(invalid()),
            });
        }
        bytes
    } else {
        value.as_bytes().to_vec()
    };
    if bytes.contains(&0) {
        return Err(invalid());
    }
    let path = path_from_git_bytes(&bytes)?;
    validate_repo_relative(&path)?;
    Ok(path)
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

pub fn story_id_from_branch(branch: &str) -> Option<String> {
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

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StoryDetails {
    pub id: String,
    pub title: String,
    pub state: String,
    pub description: String,
    pub url: String,
}

pub fn parse_story_details_json(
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
    let field = |name: &str| {
        fields
            .get(name)
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
    };
    let title = field("System.Title").trim();
    if title.is_empty() {
        return Err("Azure CLI response omitted the work item title.".to_owned());
    }
    let mut description = html_to_text(field("System.Description"))?;
    let criteria = html_to_text(field("Microsoft.VSTS.Common.AcceptanceCriteria"))?;
    let reproduction = html_to_text(field("Microsoft.VSTS.TCM.ReproSteps"))?;
    for (label, value) in [
        ("Acceptance criteria", criteria),
        ("Reproduction steps", reproduction),
    ] {
        if value.is_empty() {
            continue;
        }
        if !description.is_empty() {
            description.push_str("\n\n");
        }
        description.push_str(label);
        description.push('\n');
        description.push_str(&value);
    }
    if description.is_empty() {
        description = "No description or acceptance criteria.".to_owned();
    }
    Ok(StoryDetails {
        id: id.clone(),
        title: title.to_owned(),
        state: field("System.State").to_owned(),
        description,
        url: format!("{organization}/_workitems/edit/{id}"),
    })
}

pub fn parse_default_ado_organization(output: &str) -> Option<String> {
    output.lines().find_map(|line| {
        let (key, value) = line.split_once('=')?;
        if key.trim() != "organization" {
            return None;
        }
        let organization = value.trim().trim_end_matches('/');
        valid_ado_organization_url(organization).then(|| organization.to_owned())
    })
}

pub fn decode_azure_cli_output(output: &[u8]) -> String {
    match std::str::from_utf8(output) {
        Ok(text) => text.to_owned(),
        Err(_) => encoding_rs::WINDOWS_1252.decode(output).0.into_owned(),
    }
}

pub fn read_default_ado_organization() -> io::Result<Option<String>> {
    let azure = azure_cli_program();
    let output = azure_cli_command(&azure)
        .args(["devops", "configure", "--list"])
        .output()?;
    if !output.status.success() {
        if output.status.code() == Some(1) {
            return Ok(None);
        }
        return Err(io::Error::other(format!(
            "Could not read Azure DevOps CLI defaults: {}",
            git_diagnostic(&output.stderr).trim()
        )));
    }
    Ok(parse_default_ado_organization(&decode_azure_cli_output(
        &output.stdout,
    )))
}

pub fn fetch_story_details(story_id: &str, organization: &str) -> Result<StoryDetails, String> {
    fetch_story_details_with_command(story_id, organization, &azure_cli_program())
}

fn azure_cli_program() -> String {
    let search_path = std::env::var_os("PATH");
    azure_cli_program_from_search_path(
        std::env::var_os("AZURE_CLI_PATH").map(PathBuf::from),
        std::env::var_os("APPDATA").map(PathBuf::from),
        search_path.as_deref(),
    )
}

#[cfg(test)]
fn azure_cli_program_from(override_path: Option<PathBuf>, appdata: Option<PathBuf>) -> String {
    azure_cli_program_from_search_path(override_path, appdata, None)
}

fn azure_cli_program_from_search_path(
    override_path: Option<PathBuf>,
    appdata: Option<PathBuf>,
    search_path: Option<&OsStr>,
) -> String {
    if let Some(path) = override_path.filter(|path| path.is_file()) {
        return path.to_string_lossy().into_owned();
    }
    if cfg!(windows)
        && let Some(candidate) = appdata.map(|root| root.join("Azure").join("az.cmd"))
        && candidate.is_file()
    {
        return candidate.to_string_lossy().into_owned();
    }
    if cfg!(windows)
        && let Some(candidate) = search_path
            .into_iter()
            .flat_map(std::env::split_paths)
            .map(|directory| directory.join("az.cmd"))
            .find(|candidate| candidate.is_file())
    {
        return candidate.to_string_lossy().into_owned();
    }
    "az".to_owned()
}

fn azure_cli_command(program: &str) -> Command {
    if cfg!(windows) && program.to_ascii_lowercase().ends_with(".cmd") {
        let script = Path::new(program);
        let python = script
            .parent()
            .and_then(|wbin| wbin.parent())
            .map(|root| root.join("python.exe"));
        if let Some(python) = python.filter(|path| path.is_file()) {
            let mut command = background_command(python);
            command.args(["-IBm", "azure.cli"]);
            return command;
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            let mut command = background_command("cmd.exe");
            command
                .args(["/d", "/c"])
                .raw_arg(format!("call \"{}\"", program));
            return command;
        }
    }
    background_command(program)
}

fn fetch_story_details_with_command(
    story_id: &str,
    organization: &str,
    az_command: &str,
) -> Result<StoryDetails, String> {
    fetch_story_details_with_timeout(story_id, organization, az_command, Duration::from_secs(45))
}

fn fetch_story_details_with_timeout(
    story_id: &str,
    organization: &str,
    az_command: &str,
    timeout: Duration,
) -> Result<StoryDetails, String> {
    if story_id.is_empty() || !story_id.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err("Work item ID must contain digits only.".to_owned());
    }
    if !valid_ado_organization_url(organization.trim_end_matches('/')) {
        return Err("Invalid Azure DevOps organization URL.".to_owned());
    }
    let mut command = azure_cli_command(az_command);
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
    let (stdout_sender, stdout_receiver) = std::sync::mpsc::channel();
    thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = stdout_sender.send(stdout.read_to_end(&mut bytes).map(|_| bytes));
    });
    let (stderr_sender, stderr_receiver) = std::sync::mpsc::channel();
    thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = stderr_sender.send(stderr.read_to_end(&mut bytes).map(|_| bytes));
    });
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if started.elapsed() < timeout => {
                thread::sleep(Duration::from_millis(25));
            }
            Ok(None) => {
                stop_azure_cli_process(&mut child);
                let _ = stdout_receiver.recv_timeout(Duration::from_secs(2));
                let _ = stderr_receiver.recv_timeout(Duration::from_secs(2));
                return Err("Azure CLI timed out. Use Refresh to retry.".to_owned());
            }
            Err(error) => {
                stop_azure_cli_process(&mut child);
                let _ = stdout_receiver.recv_timeout(Duration::from_secs(2));
                let _ = stderr_receiver.recv_timeout(Duration::from_secs(2));
                return Err(format!("Could not wait for Azure CLI: {error}"));
            }
        }
    };
    let stdout = stdout_receiver
        .recv_timeout(Duration::from_secs(2))
        .map_err(|_| "Azure CLI output reader did not finish.".to_owned())?
        .map_err(|error| error.to_string())?;
    let stderr = stderr_receiver
        .recv_timeout(Duration::from_secs(2))
        .map_err(|_| "Azure CLI error reader did not finish.".to_owned())?
        .map_err(|error| error.to_string())?;
    if !status.success() {
        return Err(format!(
            "Azure CLI lookup failed. Check sign-in and organization, then retry.\n{}",
            git_diagnostic(&stderr).trim()
        ));
    }
    parse_story_details_json(&decode_azure_cli_output(&stdout), story_id, organization)
}

fn stop_azure_cli_process(child: &mut std::process::Child) {
    if cfg!(windows) {
        let _ = background_command("taskkill")
            .args(["/PID", &child.id().to_string(), "/T", "/F"])
            .output();
    }
    let _ = child.kill();
    let _ = child.wait();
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

fn html_to_text(html: &str) -> Result<String, String> {
    if html.trim().is_empty() {
        return Ok(String::new());
    }
    html2text::from_read(html.as_bytes(), 88).map_err(|error| error.to_string())
}

fn ado_organization_from_remote(remote: &str) -> Option<String> {
    let remote = remote.trim_end_matches('/');
    let remote = remote.strip_suffix(".git").unwrap_or(remote);
    if let Some(path) = remote.strip_prefix("https://dev.azure.com/") {
        let organization = path.split('/').next()?;
        return valid_ado_organization(organization)
            .then(|| format!("https://dev.azure.com/{organization}"));
    }
    if let Some(path) = remote.strip_prefix("https://") {
        let host_and_path = path.rsplit_once('@').map_or(path, |(_, rest)| rest);
        if let Some(rest) = host_and_path.strip_prefix("dev.azure.com/") {
            let organization = rest.split('/').next()?;
            return valid_ado_organization(organization)
                .then(|| format!("https://dev.azure.com/{organization}"));
        }
        let host = host_and_path.split('/').next()?;
        if let Some(organization) = host.strip_suffix(".visualstudio.com") {
            return valid_ado_organization(organization)
                .then(|| format!("https://{organization}.visualstudio.com"));
        }
    }
    for prefix in [
        "git@ssh.dev.azure.com:v3/",
        "ssh://git@ssh.dev.azure.com/v3/",
        "ssh://git@ssh.dev.azure.com:22/v3/",
    ] {
        if let Some(path) = remote.strip_prefix(prefix) {
            let organization = path.split('/').next()?;
            return valid_ado_organization(organization)
                .then(|| format!("https://dev.azure.com/{organization}"));
        }
    }
    None
}

fn ado_repository_web_url_from_remote(remote: &str) -> Option<String> {
    let remote = remote.trim_end_matches('/');
    let remote = remote.strip_suffix(".git").unwrap_or(remote);
    for prefix in [
        "git@ssh.dev.azure.com:v3/",
        "ssh://git@ssh.dev.azure.com/v3/",
        "ssh://git@ssh.dev.azure.com:22/v3/",
    ] {
        if let Some(path) = remote.strip_prefix(prefix) {
            let mut segments = path.split('/');
            let organization = segments.next()?;
            let project = segments.next()?;
            let repo = segments.next()?;
            if segments.next().is_none()
                && valid_ado_organization(organization)
                && valid_ado_path_segment(project)
                && valid_ado_path_segment(repo)
            {
                return Some(format!(
                    "https://dev.azure.com/{organization}/{project}/_git/{repo}"
                ));
            }
        }
    }
    if let Some(path) = remote.strip_prefix("https://") {
        let host_and_path = path.rsplit_once('@').map_or(path, |(_, rest)| rest);
        if let Some(rest) = host_and_path.strip_prefix("dev.azure.com/") {
            let mut segments = rest.split('/');
            let organization = segments.next()?;
            let project = segments.next()?;
            let git_marker = segments.next()?;
            let repo = segments.next()?;
            if git_marker.eq_ignore_ascii_case("_git")
                && segments.next().is_none()
                && valid_ado_organization(organization)
                && valid_ado_path_segment(project)
                && valid_ado_path_segment(repo)
            {
                return Some(format!(
                    "https://dev.azure.com/{organization}/{project}/_git/{repo}"
                ));
            }
        }
        let (host, rest) = host_and_path.split_once('/')?;
        if let Some(organization) = host.strip_suffix(".visualstudio.com") {
            let rest = rest.strip_prefix("DefaultCollection/").unwrap_or(rest);
            let mut segments = rest.split('/');
            let project = segments.next()?;
            let git_marker = segments.next()?;
            let repo = segments.next()?;
            if git_marker.eq_ignore_ascii_case("_git")
                && segments.next().is_none()
                && valid_ado_organization(organization)
                && valid_ado_path_segment(project)
                && valid_ado_path_segment(repo)
            {
                return Some(format!(
                    "https://dev.azure.com/{organization}/{project}/_git/{repo}"
                ));
            }
        }
    }
    None
}

fn valid_ado_path_segment(segment: &str) -> bool {
    !segment.is_empty()
        && segment != "."
        && segment != ".."
        && !segment
            .bytes()
            .any(|byte| byte.is_ascii_control() || matches!(byte, b'?' | b'#' | b'\\' | b'"'))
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
                    is_submodule: false,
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
                let mode_count = if record[0] == b'u' { 4 } else { 3 };
                let is_submodule = fields[2].starts_with(b"S")
                    || fields[3..3 + mode_count]
                        .iter()
                        .any(|mode| *mode == b"160000");
                statuses.push(FileStatus {
                    path: path_from_git_bytes(fields[path_index])?,
                    index_status: porcelain_status_char(xy[0]),
                    worktree_status: porcelain_status_char(xy[1]),
                    is_submodule,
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

fn is_full_object_id(value: &str) -> bool {
    matches!(value.len(), 40 | 64) && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn parse_commit_summaries(bytes: &[u8]) -> io::Result<Vec<CommitSummary>> {
    let fields: Vec<&[u8]> = bytes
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

fn checked_output(output: Output, operation: &str) -> io::Result<Output> {
    if output.status.success() {
        Ok(output)
    } else {
        let stderr = git_diagnostic(&output.stderr);
        Err(io::Error::other(format!(
            "could not {operation}: {}",
            stderr.trim()
        )))
    }
}

fn index_entry_records(
    repository: &Repository,
    index_file: Option<&Path>,
) -> io::Result<HashMap<Vec<u8>, Vec<u8>>> {
    let mut command = git_command();
    command
        .args(["--literal-pathspecs", "ls-files", "--stage", "-z"])
        .current_dir(repository.root());
    if let Some(index_file) = index_file {
        command.env("GIT_INDEX_FILE", index_file);
    }
    let output = checked_output(command.output()?, "read index entries")?;
    let mut entries = HashMap::new();
    for record in output.stdout.split_inclusive(|byte| *byte == 0) {
        if record.is_empty() {
            continue;
        }
        let Some(tab) = record.iter().position(|byte| *byte == b'\t') else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "malformed index entry",
            ));
        };
        let mut key = record[..tab].to_vec();
        key.extend_from_slice(&record[tab + 1..]);
        entries.insert(key, record.to_vec());
    }
    Ok(entries)
}

fn apply_index_entry_delta(
    repository: &Repository,
    original: &HashMap<Vec<u8>, Vec<u8>>,
    updated: &HashMap<Vec<u8>, Vec<u8>>,
) -> io::Result<()> {
    let current = index_entry_records(repository, None)?;
    let mut changes = Vec::new();
    for (key, old) in original {
        match updated.get(key) {
            Some(new) if new == old => {}
            Some(new) => {
                if current.get(key) != Some(old) {
                    return Err(io::Error::new(
                        io::ErrorKind::Interrupted,
                        "index changed while the selected lines were being applied; refresh and try again",
                    ));
                }

                changes.extend_from_slice(new);
            }
            None => {
                if current.get(key) != Some(old) {
                    return Err(io::Error::new(
                        io::ErrorKind::Interrupted,
                        "index changed while the selected lines were being applied; refresh and try again",
                    ));
                }
                let tab = old.iter().position(|byte| *byte == b'\t').ok_or_else(|| {
                    io::Error::new(io::ErrorKind::InvalidData, "malformed index entry")
                })?;
                changes.extend_from_slice(b"0 0000000000000000000000000000000000000000\t");
                changes.extend_from_slice(&old[tab + 1..]);
            }
        }
    }
    for (key, new) in updated {
        if !original.contains_key(key) {
            if current.contains_key(key) {
                return Err(io::Error::new(
                    io::ErrorKind::Interrupted,
                    "index changed while the selected lines were being applied; refresh and try again",
                ));
            }
            changes.extend_from_slice(new);
        }
    }
    if changes.is_empty() {
        return Ok(());
    }
    let mut child = git_command()
        .args(["update-index", "-z", "--index-info"])
        .current_dir(repository.root())
        .stdin(Stdio::piped())
        .spawn()?;
    child
        .stdin
        .take()
        .ok_or_else(|| io::Error::other("could not open git update-index input"))?
        .write_all(&changes)?;
    checked_output(child.wait_with_output()?, "commit selected index entries").map(|_| ())
}

fn git_diagnostic(bytes: &[u8]) -> String {
    match std::str::from_utf8(bytes) {
        Ok(text) => text.to_owned(),
        Err(_) => format!(
            "{}\n[diagnostic bytes: {}]",
            String::from_utf8_lossy(bytes),
            bytes
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect::<Vec<_>>()
                .join(" ")
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn git_processes_use_an_isolated_global_config() {
        let key = "gitGuiRustTest.isolation";
        let output = background_command("git")
            .args(["config", "--global", "--replace-all", key, "enabled"])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "could not write isolated global config: {}",
            String::from_utf8_lossy(&output.stderr)
        );

        let origins = background_command("git")
            .args(["config", "--global", "--show-origin", "--get", key])
            .output()
            .unwrap();
        assert!(origins.status.success());
        let origin = String::from_utf8_lossy(&origins.stdout);
        assert!(
            origin.contains("git-gui-rust-test-config-") && origin.contains("global.gitconfig"),
            "Git used an unexpected global config origin: {origin}"
        );
        let cleanup = background_command("git")
            .args(["config", "--global", "--unset-all", key])
            .output()
            .unwrap();
        assert!(
            cleanup.status.success(),
            "could not clean isolated global config: {}",
            String::from_utf8_lossy(&cleanup.stderr)
        );
    }

    #[test]
    fn cached_config_reads_match_git_output() {
        let repository = TempRepository::new();
        repository.git(["init", "-q"]);
        fs::write(
            repository.path.join(".git").join("included.cfg"),
            "[cacheTest]\n\tincluded = fromInclude\n",
        )
        .unwrap();
        let mut config = fs::OpenOptions::new()
            .append(true)
            .open(repository.path.join(".git").join("config"))
            .unwrap();
        config
            .write_all(
                b"[cacheTest]\n\tflag\n\tempty =\n\tMixed = Yes\n\tnumber = 2\n\tzero = 0\n\
                  \tbad = maybe\n\tmulti = first\n\tmulti = second\n\
                  \ttemplate = templates/message.txt\n\thome = ~/message.txt\n\
                  [include]\n\tpath = included.cfg\n\
                  [remote \"Origin\"]\n\turl = https://example.invalid/repo.git\n\
                  [guitool \"Run It\"]\n\tcmd = echo run\n",
            )
            .unwrap();
        drop(config);

        let queries: &[&[&str]] = &[
            &["--get", "cachetest.flag"],
            &["--null", "--get", "cachetest.flag"],
            &["--get", "cachetest.empty"],
            &["--type=bool", "--get", "cachetest.flag"],
            &["--type=bool", "--get", "cachetest.empty"],
            &["--type=bool", "--get", "CACHETEST.MIXED"],
            &["--type=bool", "--get", "cachetest.number"],
            &["--null", "--type=bool", "--get", "cachetest.zero"],
            &["--type=bool", "--get", "cachetest.bad"],
            &["--get", "cachetest.multi"],
            &["--null", "--get-all", "cachetest.multi"],
            &["--null", "--path", "--get", "cachetest.template"],
            &["--path", "--get", "cachetest.home"],
            &["--path", "--get", "cachetest.missing"],
            &["--get", "cachetest.included"],
            &["--local", "--get", "cachetest.included"],
            &["--get", "cachetest.missing"],
            &["--type=bool", "--get", "cachetest.missing"],
            &["--get", "remote.Origin.url"],
            &["--get", "remote.origin.url"],
            &["--get-regexp", r"^cachetest\."],
            &["--null", "--get-regexp", r"^cacheTest\."],
            &["--local", "--get-regexp", r"^remote\..*\.url$"],
            &["--local", "--null", "--get-regexp", r"^guitool\..*\.cmd$"],
            &["--get-regexp", r"^nomatch\."],
            &["--global", "--get", "cachetest.flag"],
        ];
        for query in queries {
            let expected = background_command("git")
                .arg("config")
                .args(*query)
                .current_dir(&repository.path)
                .output()
                .unwrap();
            let actual = git_config_output(Some(&repository.path), query).unwrap();
            assert_eq!(
                (actual.status.code(), actual.stdout),
                (expected.status.code(), expected.stdout),
                "git config {query:?}"
            );
        }
    }

    #[test]
    fn cached_config_reads_see_changes_made_outside_the_cache() {
        let repository = TempRepository::new();
        repository.git(["init", "-q"]);
        let read = || {
            let output =
                git_config_output(Some(&repository.path), &["--get", "cachetest.value"]).unwrap();
            (output.status.code(), output.stdout)
        };
        assert_eq!(read(), (Some(1), Vec::new()));

        repository.git(["config", "cachetest.value", "one"]);
        assert_eq!(read(), (Some(0), b"one\n".to_vec()));
        repository.git(["config", "cachetest.value", "two"]);
        assert_eq!(read(), (Some(0), b"two\n".to_vec()));

        let write = git_config_output(
            Some(&repository.path),
            &["--local", "--replace-all", "cachetest.value", "three"],
        )
        .unwrap();
        assert!(write.status.success());
        assert_eq!(read(), (Some(0), b"three\n".to_vec()));
    }

    #[test]
    fn conflict_base_preview_reads_stage_one_and_handles_missing_or_unsupported_stages() {
        let temp = TempRepository::new();
        temp.git(["init", "-q"]);
        temp.configure_identity();
        fs::write(temp.path.join("base.txt"), "base contents\n").unwrap();
        temp.git(["add", "base.txt"]);
        temp.git(["commit", "-qm", "base"]);
        let main = Repository::open(&temp.path).unwrap().head_label().unwrap();
        temp.git(["switch", "-q", "-c", "theirs"]);
        fs::write(temp.path.join("base.txt"), "theirs\n").unwrap();
        temp.git(["commit", "-qam", "theirs"]);
        temp.git(["switch", "-q", main.as_str()]);
        fs::write(temp.path.join("base.txt"), "ours\n").unwrap();
        temp.git(["commit", "-qam", "ours"]);
        let output = background_command("git")
            .args(["merge", "theirs"])
            .current_dir(&temp.path)
            .output()
            .unwrap();
        assert!(!output.status.success());
        let repository = Repository::open(&temp.path).unwrap();
        assert_eq!(
            repository
                .conflict_base_contents("base.txt")
                .unwrap()
                .unwrap(),
            b"base contents\n"
        );
        assert!(repository.conflict_base_contents("missing").is_err());
        assert!(repository.conflict_base_contents("../outside").is_err());
        assert!(repository.merge_in_progress().unwrap());
        assert!(
            repository
                .snapshot()
                .unwrap()
                .statuses
                .iter()
                .any(|status| status.path == Path::new("base.txt") && status.is_unmerged())
        );
        assert!(
            fs::read_to_string(temp.path.join("base.txt"))
                .unwrap()
                .contains("<<<<<<<")
        );

        temp.git(["merge", "--abort"]);
        temp.git(["switch", "-q", "-c", "add-theirs"]);
        fs::write(temp.path.join("added.txt"), "theirs\n").unwrap();
        temp.git(["add", "added.txt"]);
        temp.git(["commit", "-qam", "add on theirs"]);
        temp.git(["switch", "-q", main.as_str()]);
        fs::write(temp.path.join("added.txt"), "ours\n").unwrap();
        temp.git(["add", "added.txt"]);
        temp.git(["commit", "-qm", "add on ours"]);
        let output = background_command("git")
            .args(["merge", "add-theirs"])
            .current_dir(&temp.path)
            .output()
            .unwrap();
        assert!(!output.status.success());
        assert_eq!(
            repository.conflict_base_contents("added.txt").unwrap(),
            None
        );
        assert!(
            repository
                .conflict_base_contents("added.txt/child")
                .is_err()
        );
    }

    #[test]
    fn configured_gui_merge_tool_runs_and_git_stages_its_result() {
        let temp = TempRepository::new();
        temp.git(["init", "-q"]);
        temp.configure_identity();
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
        let repository = Repository::open(&temp.path).unwrap();
        temp.git(["config", "merge.guitool", ""]);
        let missing_tool = repository.run_merge_tool("conflict.txt").unwrap_err();
        assert!(missing_tool.to_string().contains("merge.guitool"));
        temp.git(["config", "--unset", "merge.guitool"]);
        temp.git(["config", "merge.tool", "fixture"]);
        temp.git([
            "config",
            "mergetool.fixture.cmd",
            "printf '%s|%s|%s|%s' \"$BASE\" \"$LOCAL\" \"$REMOTE\" \"$MERGED\" > \"$MERGED.marker\"",
        ]);
        temp.git(["config", "mergetool.fixture.trustExitCode", "true"]);
        repository.run_merge_tool("conflict.txt").unwrap();
        let recorded = fs::read_to_string(temp.path.join("conflict.txt.marker")).unwrap();
        assert!(recorded.ends_with("|conflict.txt"));
        for path in recorded.split('|').take(3) {
            assert!(
                !path.is_empty(),
                "Git should supply all merge temporary paths"
            );
        }
        assert!(repository.merge_in_progress().unwrap());
        assert!(
            repository
                .snapshot()
                .unwrap()
                .statuses
                .iter()
                .any(|status| {
                    status.path == Path::new("conflict.txt")
                        && status.is_staged()
                        && !status.is_unmerged()
                })
        );
        assert!(fs::read_to_string(temp.path.join("conflict.txt")).is_ok());
        assert!(repository.run_merge_tool("../outside").is_err());
    }

    #[test]
    fn parent_blame_follows_renames_and_maps_lines_at_the_attributed_commit() {
        let temp = TempRepository::new();
        temp.git(["init", "-q"]);
        temp.configure_identity();
        temp.git(["config", "core.autocrlf", "false"]);
        temp.git(["config", "core.quotePath", "true"]);
        let old_path = Path::new("old [1] \u{e9}.txt");
        let new_path = Path::new("renamed [1] \u{e9}.txt");
        let initial: Vec<_> = (1..=20).map(|n| format!("line {n:02}")).collect();
        fs::write(temp.path.join(old_path), initial.join("\n") + "\n").unwrap();
        temp.git(["add", "--all"]);
        temp.git(["commit", "-qm", "initial"]);
        let repository = Repository::open(&temp.path).unwrap();
        let root = repository.tree_files("HEAD").unwrap().remove(0).commit_id;
        fs::rename(temp.path.join(old_path), temp.path.join(new_path)).unwrap();
        let mut changed = initial.clone();
        changed.remove(4);
        changed.splice(
            0..0,
            ["inserted first".to_owned(), "inserted second".to_owned()],
        );
        let middle = changed.iter().position(|line| line == "line 10").unwrap();
        changed[middle] = "changed middle".to_owned();
        changed.push("inserted last".to_owned());
        fs::write(temp.path.join(new_path), changed.join("\n") + "\n").unwrap();
        temp.git(["add", "--all"]);
        temp.git(["commit", "-qm", "rename and edit"]);
        let changed_commit = repository.tree_files("HEAD").unwrap().remove(0).commit_id;
        changed.insert(0, "later insertion".to_owned());
        fs::write(temp.path.join(new_path), changed.join("\n") + "\n").unwrap();
        temp.git(["add", "--all"]);
        temp.git(["commit", "-qm", "later change"]);
        let snapshot = repository.tree_files("HEAD").unwrap().remove(0);
        fs::write(temp.path.join(new_path), "keep working draft\n").unwrap();
        let before = repository.status().unwrap();
        let lines = repository
            .blame_file(&snapshot.commit_id, new_path)
            .unwrap();
        let line = lines
            .iter()
            .find(|line| line.text == "changed middle")
            .unwrap();
        assert_eq!(line.commit_id, changed_commit);
        assert_eq!(line.original_path, new_path);
        assert_eq!(line.original_line_number, 11);
        assert_eq!(line.line_number, 12);
        let previous = line.previous.as_ref().unwrap();
        assert_eq!(previous.commit_id, root);
        assert_eq!(previous.path, old_path);
        for (text, expected_line) in [
            ("changed middle", 10),
            ("inserted first", 1),
            ("inserted second", 1),
            ("inserted last", 20),
        ] {
            let line = lines.iter().find(|line| line.text == text).unwrap();
            let parent = repository.blame_parent(line).unwrap();
            assert_eq!(parent.commit_id, root);
            assert_eq!(parent.path, old_path);
            assert_eq!(parent.line_number, expected_line);
            assert_eq!(
                parent
                    .lines
                    .iter()
                    .map(|line| &line.text)
                    .collect::<Vec<_>>(),
                initial.iter().collect::<Vec<_>>()
            );
            assert!(
                repository
                    .blame_parent(&parent.lines[0])
                    .unwrap_err()
                    .to_string()
                    .contains("no earlier file version")
            );
        }
        assert_eq!(repository.status().unwrap(), before);
        assert_eq!(
            fs::read_to_string(temp.path.join(new_path)).unwrap(),
            "keep working draft\n"
        );
    }

    #[test]
    fn blame_paths_decode_git_quoting_and_reject_malformed_or_escaping_paths() {
        for (encoded, expected) in [
            (r#""file \303\251.txt""#, "file \u{e9}.txt"),
            (r#""file\tname\n.txt""#, "file\tname\n.txt"),
            ("literal [1] space.txt", "literal [1] space.txt"),
        ] {
            assert_eq!(
                super::parse_blame_path(encoded).unwrap(),
                Path::new(expected)
            );
        }
        for encoded in [
            r#""missing end"#,
            r#""bad\q""#,
            r#""bad\777""#,
            r#""bad\00""#,
            r#""bad\000""#,
            "../outside",
            "/outside",
            "",
        ] {
            assert!(super::parse_blame_path(encoded).is_err(), "{encoded}");
        }
    }

    #[test]
    fn blame_tracks_authors_at_the_pinned_commit_with_literal_paths() {
        let temp = TempRepository::new();
        temp.git(["init", "-q"]);
        temp.configure_identity();
        temp.git(["config", "core.autocrlf", "false"]);
        let path = Path::new("file [1] \u{e9}.txt");
        fs::write(temp.path.join(path), "first\nsecond\n").unwrap();
        temp.git(["add", "--all"]);
        temp.git(["commit", "-qm", "initial lines"]);
        let repository = Repository::open(&temp.path).unwrap();
        let first = repository.tree_files("HEAD").unwrap().remove(0);
        fs::write(
            temp.path.join(path),
            "first\nchanged\n\nlast without newline",
        )
        .unwrap();
        temp.git(["add", "--all"]);
        temp.git([
            "-c",
            "user.name=Second Author",
            "commit",
            "-qm",
            "change lines",
        ]);
        let snapshot = repository.tree_files("HEAD").unwrap().remove(0);
        temp.git(["commit", "--allow-empty", "-qm", "later commit"]);
        fs::write(temp.path.join(path), "uncommitted draft\n").unwrap();
        let lines = repository
            .blame_file(&snapshot.commit_id, &snapshot.path)
            .unwrap();
        assert_eq!(lines.len(), 4);
        assert_eq!(lines[0].commit_id, first.commit_id);
        assert_eq!(lines[0].author, "Rust Git GUI Test");
        assert_eq!(lines[0].summary, "initial lines");
        for line in &lines[1..] {
            assert_eq!(line.commit_id, snapshot.commit_id);
            assert_eq!(line.author, "Second Author");
            assert_eq!(line.summary, "change lines");
        }
        assert_eq!(
            lines
                .iter()
                .map(|line| line.line_number)
                .collect::<Vec<_>>(),
            [1, 2, 3, 4]
        );
        assert_eq!(
            lines
                .iter()
                .map(|line| line.text.as_str())
                .collect::<Vec<_>>(),
            ["first", "changed", "", "last without newline"]
        );
        let old = repository.blame_file(&first.commit_id, path).unwrap();
        assert_eq!(
            old.iter()
                .map(|line| line.text.as_str())
                .collect::<Vec<_>>(),
            ["first", "second"]
        );
        assert!(repository.blame_file("HEAD", path).is_err());
        assert!(
            repository
                .blame_file(&first.commit_id, Path::new("../outside"))
                .is_err()
        );
        assert!(
            repository
                .blame_file(&first.commit_id, Path::new("missing"))
                .is_err()
        );
        assert_eq!(
            fs::read_to_string(temp.path.join(path)).unwrap(),
            "uncommitted draft\n"
        );
    }

    #[test]
    fn committed_file_browser_reads_snapshot_blobs_without_touching_worktree() {
        let temp = TempRepository::new();
        temp.git(["init", "-q"]);
        temp.configure_identity();
        fs::create_dir(temp.path.join("folder with spaces")).unwrap();
        let name = PathBuf::from("folder with spaces").join("file \u{e9}.txt");
        fs::write(temp.path.join(&name), "first\n").unwrap();
        fs::write(temp.path.join("-binary.dat"), [0, 255, 1]).unwrap();
        temp.git(["add", "--all"]);
        temp.git(["commit", "-qm", "first"]);
        fs::write(temp.path.join(&name), "second\n").unwrap();
        temp.git(["add", "--all"]);
        temp.git(["commit", "-qm", "second"]);
        fs::write(temp.path.join(&name), "uncommitted draft\n").unwrap();
        let repository = Repository::open(&temp.path).unwrap();
        let files = repository.tree_files("HEAD~1").unwrap();
        assert_eq!(files.len(), 2);
        let text = files.iter().find(|file| file.path == name).unwrap();
        assert_eq!(
            repository.blob_contents(&text.object_id).unwrap(),
            b"first\n"
        );
        let binary = files
            .iter()
            .find(|file| file.path == Path::new("-binary.dat"))
            .unwrap();
        assert_eq!(
            repository.blob_contents(&binary.object_id).unwrap(),
            [0, 255, 1]
        );
        let current = repository.tree_files("HEAD").unwrap();
        let text = current.iter().find(|file| file.path == name).unwrap();
        assert_eq!(
            repository.blob_contents(&text.object_id).unwrap(),
            b"second\n"
        );
        assert_eq!(
            fs::read_to_string(temp.path.join(&name)).unwrap(),
            "uncommitted draft\n"
        );
        assert!(repository.tree_files("--all").is_err());
        assert!(repository.tree_files("missing").is_err());
        assert!(repository.blob_contents("--batch").is_err());
        let commit = repository.git_output(["rev-parse", "HEAD"]).unwrap();
        assert!(
            repository
                .blob_contents(String::from_utf8_lossy(&commit.stdout).trim())
                .is_err()
        );
    }

    #[test]
    fn committed_file_browser_reports_gitlink_commit_without_reading_it_as_blob() {
        let temp = TempRepository::new();
        temp.git(["init", "-q"]);
        temp.configure_identity();
        fs::write(temp.path.join("tracked.txt"), "tracked\n").unwrap();
        temp.git(["add", "tracked.txt"]);
        temp.git(["commit", "-qm", "initial"]);
        let repository = Repository::open(&temp.path).unwrap();
        let target = repository
            .git_output(["rev-parse", "HEAD"])
            .unwrap()
            .stdout
            .split(|byte| byte.is_ascii_whitespace())
            .next()
            .unwrap()
            .to_owned();
        let target = String::from_utf8(target).unwrap();
        temp.git([
            "update-index",
            "--add",
            "--cacheinfo",
            "160000",
            target.as_str(),
            "module",
        ]);
        temp.git(["commit", "-qm", "add gitlink"]);

        let repository = Repository::open(&temp.path).unwrap();
        assert_eq!(repository.tree_files("HEAD").unwrap().len(), 1);
        let submodules = repository.tree_submodules("HEAD").unwrap();
        assert_eq!(submodules.len(), 1);
        assert!(submodules[0].is_submodule);
        assert_eq!(submodules[0].path, Path::new("module"));
        assert_eq!(submodules[0].object_id, target);
    }

    #[test]
    fn working_tree_browser_lists_visible_files_and_reads_live_contents() {
        let temp = TempRepository::new();
        temp.git(["init", "-q"]);
        temp.configure_identity();
        fs::write(temp.path.join(".gitignore"), "ignored.*\n").unwrap();
        fs::write(temp.path.join("tracked.txt"), "committed\n").unwrap();
        fs::write(temp.path.join("deleted.txt"), "committed\n").unwrap();
        temp.git(["add", "--all"]);
        temp.git(["commit", "-qm", "initial"]);

        fs::write(temp.path.join("tracked.txt"), "working change\n").unwrap();
        fs::remove_file(temp.path.join("deleted.txt")).unwrap();
        fs::write(temp.path.join("new file.txt"), "untracked contents\n").unwrap();
        fs::write(temp.path.join("ignored.tmp"), "ignored contents\n").unwrap();

        let repository = Repository::open(&temp.path).unwrap();
        let before = repository.status().unwrap();
        assert_eq!(
            repository.working_tree_files().unwrap(),
            [
                PathBuf::from(".gitignore"),
                PathBuf::from("new file.txt"),
                PathBuf::from("tracked.txt"),
            ]
        );
        assert_eq!(
            repository
                .working_tree_file_contents(Path::new("tracked.txt"))
                .unwrap(),
            b"working change\n"
        );
        assert_eq!(
            repository
                .working_tree_file_contents(Path::new("new file.txt"))
                .unwrap(),
            b"untracked contents\n"
        );
        assert!(
            repository
                .working_tree_file_contents(Path::new("../outside"))
                .is_err()
        );
        assert_eq!(repository.status().unwrap(), before);
    }

    #[test]
    fn branch_actions_use_branch_refs_when_a_tag_has_the_same_name() {
        let temp = TempRepository::new();
        temp.git(["init", "-q"]);
        temp.configure_identity();
        temp.git(["commit", "--allow-empty", "-qm", "first"]);
        temp.git(["branch", "target"]);
        temp.git(["commit", "--allow-empty", "-qm", "second"]);
        temp.git(["branch", "release"]);
        let repository = Repository::open(&temp.path).unwrap();
        repository.create_tag("release", "HEAD~1", None).unwrap();
        assert!(
            repository
                .branches()
                .unwrap()
                .contains(&"release".to_owned())
        );
        repository.switch_branch("target").unwrap();
        repository.merge_branch("release").unwrap();
        assert_eq!(
            repository.git_output(["rev-parse", "HEAD"]).unwrap().stdout,
            repository
                .git_output(["rev-parse", "refs/heads/release"])
                .unwrap()
                .stdout,
        );
        repository.switch_branch("release").unwrap();
        assert_eq!(repository.head_label().unwrap(), "release");
        assert!(repository.delete_branch("release").is_err());
    }

    #[test]
    fn remote_tags_are_explicit_nonforcing_cancellable_and_keep_local_refs() {
        let temp = TempRepository::new();
        temp.git(["init", "-q"]);
        temp.configure_identity();
        temp.git(["commit", "--allow-empty", "-qm", "first"]);
        temp.git(["commit", "--allow-empty", "-qm", "second"]);
        let remote_path = temp.path.join("remote with spaces.git");
        temp.git(["init", "--bare", "-q", remote_path.to_str().unwrap()]);
        let repository = Repository::open(&temp.path).unwrap();
        repository
            .add_remote("origin", remote_path.to_str().unwrap())
            .unwrap();
        temp.git(["branch", "release"]);
        temp.git(["push", "origin", "refs/heads/release:refs/heads/release"]);
        repository
            .create_tag("release", "HEAD~1", Some("first release"))
            .unwrap();
        repository
            .create_tag("not-selected", "HEAD", Some("not pushed"))
            .unwrap();
        temp.git(["config", "push.followTags", "true"]);
        let token = CancellationToken::default();
        assert!(repository.remote_tags("origin", &token).unwrap().is_empty());
        repository.push_tag("origin", "release", &token).unwrap();
        assert_eq!(
            repository.remote_tags("origin", &token).unwrap(),
            ["release"]
        );
        let original = repository
            .git_output(["ls-remote", "--tags", "--refs", "origin"])
            .unwrap()
            .stdout;
        repository.delete_tag("release").unwrap();
        repository.create_tag("release", "HEAD", None).unwrap();
        assert!(repository.push_tag("origin", "release", &token).is_err());
        assert_eq!(
            repository
                .git_output(["ls-remote", "--tags", "--refs", "origin"])
                .unwrap()
                .stdout,
            original
        );
        assert!(repository.push_tag("origin", "missing", &token).is_err());
        assert!(
            repository
                .delete_remote_tag("origin", "release:refs/heads/release", &token)
                .is_err()
        );
        let cancelled = CancellationToken::default();
        cancelled.cancel();
        for result in [
            repository.remote_tags("origin", &cancelled).map(|_| ()),
            repository.push_tag("origin", "release", &cancelled),
            repository.delete_remote_tag("origin", "release", &cancelled),
        ] {
            assert_eq!(result.unwrap_err().kind(), io::ErrorKind::Interrupted);
        }
        repository
            .delete_remote_tag("origin", "release", &token)
            .unwrap();
        assert!(repository.remote_tags("origin", &token).unwrap().is_empty());
        assert!(repository.tags().unwrap().contains(&"release".to_owned()));
        repository
            .git_output(["show-ref", "--verify", "refs/heads/release"])
            .unwrap();
        let branch = repository
            .git_output(["ls-remote", "--heads", "origin", "release"])
            .unwrap();
        assert!(String::from_utf8_lossy(&branch.stdout).contains("refs/heads/release"));
    }

    #[test]
    fn local_tags_support_annotations_targets_and_safe_deletion() {
        let temp = TempRepository::new();
        temp.git(["init", "-q"]);
        temp.configure_identity();
        temp.git(["commit", "--allow-empty", "-qm", "first"]);
        temp.git(["commit", "--allow-empty", "-qm", "second"]);
        temp.git(["config", "tag.gpgSign", "true"]);
        let repository = Repository::open(&temp.path).unwrap();
        repository
            .create_tag("release/light", "HEAD~1", None)
            .unwrap();
        repository
            .create_tag(
                "release/annotated",
                "HEAD",
                Some("Release notes\n\nDetails"),
            )
            .unwrap();
        assert_eq!(
            repository.tags().unwrap(),
            ["release/annotated", "release/light"]
        );
        for (tag, kind) in [("release/light", "commit"), ("release/annotated", "tag")] {
            let output = repository
                .git_output(["cat-file", "-t", &format!("refs/tags/{tag}")])
                .unwrap();
            assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), kind);
        }
        let first = repository.git_output(["rev-parse", "HEAD~1"]).unwrap();
        let light = repository
            .git_output(["rev-parse", "refs/tags/release/light"])
            .unwrap();
        assert_eq!(first.stdout, light.stdout);
        let annotation = repository
            .git_output(["cat-file", "-p", "refs/tags/release/annotated"])
            .unwrap();
        assert!(String::from_utf8_lossy(&annotation.stdout).contains("Release notes\n\nDetails"));
        assert!(
            repository
                .create_tag("release/light", "HEAD", None)
                .is_err()
        );
        assert_eq!(
            repository
                .git_output(["rev-parse", "refs/tags/release/light"])
                .unwrap()
                .stdout,
            first.stdout
        );
        for (name, target, message) in [
            ("bad name", "HEAD", None),
            ("--force", "HEAD", None),
            ("", "HEAD", None),
            ("invalid-target", "--all", None),
            ("missing-target", "missing", None),
            ("blank-note", "HEAD", Some(" ")),
        ] {
            assert!(repository.create_tag(name, target, message).is_err());
        }
        assert_eq!(repository.tags().unwrap().len(), 2);
        repository.delete_tag("release/light").unwrap();
        assert!(repository.delete_tag("missing").is_err());
        assert_eq!(repository.tags().unwrap(), ["release/annotated"]);
        let head = repository.git_output(["rev-parse", "HEAD"]).unwrap();
        let tagged = repository
            .git_output(["rev-parse", "release/annotated^{commit}"])
            .unwrap();
        assert_eq!(head.stdout, tagged.stdout);
    }

    #[test]
    fn remote_management_validates_input_and_preserves_existing_configuration() {
        let temp = TempRepository::new();
        temp.git(["init", "-q"]);
        let repository = Repository::open(&temp.path).unwrap();
        for (name, url) in [
            ("", "repository"),
            ("origin", " "),
            ("bad name", "repository"),
        ] {
            assert!(repository.add_remote(name, url).is_err());
        }
        assert!(repository.remotes().unwrap().is_empty());
        let source = temp.path.join("source with spaces");
        let source = source.to_str().unwrap();
        repository.add_remote("origin", source).unwrap();
        assert!(repository.add_remote("origin", "different").is_err());
        let output = repository
            .git_output(["remote", "get-url", "origin"])
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), source);
        assert!(repository.remove_remote("missing").is_err());
        assert_eq!(repository.remotes().unwrap(), ["origin"]);
        repository.remove_remote("origin").unwrap();
        assert!(repository.remotes().unwrap().is_empty());
        repository.add_remote("--mirror", source).unwrap();
        assert_eq!(repository.remotes().unwrap(), ["--mirror"]);
        repository.remove_remote("--mirror").unwrap();
        assert!(repository.remotes().unwrap().is_empty());
    }

    #[test]
    fn creates_and_clones_local_repositories_without_overwriting() {
        let temp = TempRepository::new();
        let source = temp.path.join("source");
        let repository = Repository::create(&source).unwrap();
        assert_eq!(repository.root(), source);
        assert_eq!(
            Repository::create(&source).err().unwrap().kind(),
            io::ErrorKind::AlreadyExists
        );
        assert!(Repository::create("relative-repository").is_err());
        temp.git([
            "-C",
            source.to_str().unwrap(),
            "config",
            "user.name",
            "Rust Git GUI Test",
        ]);
        temp.git([
            "-C",
            source.to_str().unwrap(),
            "config",
            "user.email",
            "rust-git-gui@example.invalid",
        ]);
        temp.git([
            "-C",
            source.to_str().unwrap(),
            "config",
            "commit.gpgsign",
            "false",
        ]);
        fs::write(source.join("tracked.txt"), "test contents\n").unwrap();
        temp.git(["-C", source.to_str().unwrap(), "add", "tracked.txt"]);
        temp.git(["-C", source.to_str().unwrap(), "commit", "-qm", "initial"]);

        let target = temp.path.join("clone");
        let clone = Repository::clone_from(
            source.to_str().unwrap(),
            &target,
            CloneMode::Standard,
            true,
            &CancellationToken::default(),
        )
        .unwrap();
        assert_eq!(clone.root(), target);
        assert_eq!(
            fs::read_to_string(target.join("tracked.txt"))
                .unwrap()
                .replace("\r\n", "\n"),
            "test contents\n"
        );
        let occupied = temp.path.join("occupied");
        fs::create_dir(&occupied).unwrap();
        fs::write(occupied.join("keep.txt"), "do not overwrite").unwrap();
        assert!(
            Repository::clone_from(
                source.to_str().unwrap(),
                &occupied,
                CloneMode::Standard,
                false,
                &CancellationToken::default()
            )
            .is_err()
        );
        assert_eq!(
            fs::read_to_string(occupied.join("keep.txt")).unwrap(),
            "do not overwrite"
        );
        let cancelled = CancellationToken::default();
        cancelled.cancel();
        let cancelled_target = temp.path.join("cancelled");
        assert_eq!(
            Repository::clone_from(
                source.to_str().unwrap(),
                &cancelled_target,
                CloneMode::Standard,
                false,
                &cancelled
            )
            .err()
            .unwrap()
            .kind(),
            io::ErrorKind::Interrupted
        );
        assert!(!cancelled_target.exists());

        let full_path = temp.path.join("full copy");
        let full = Repository::clone_from(
            source.to_str().unwrap(),
            &full_path,
            CloneMode::FullCopy,
            false,
            &CancellationToken::default(),
        )
        .unwrap();
        let shared_path = temp.path.join("shared clone");
        let shared = Repository::clone_from(
            source.to_str().unwrap(),
            &shared_path,
            CloneMode::Shared,
            false,
            &CancellationToken::default(),
        )
        .unwrap();
        assert!(!full.git_dir.join("objects/info/alternates").exists());
        assert!(shared.git_dir.join("objects/info/alternates").is_file());
        temp.git([
            "-C",
            shared_path.to_str().unwrap(),
            "cat-file",
            "-e",
            "HEAD",
        ]);
        fs::rename(&source, temp.path.join("moved source")).unwrap();
        temp.git(["-C", full_path.to_str().unwrap(), "fsck", "--full"]);
        let shared_objects = background_command("git")
            .args(["cat-file", "-e", "HEAD"])
            .current_dir(&shared_path)
            .output()
            .unwrap();
        assert!(
            !shared_objects.status.success(),
            "shared clone should depend on objects in its original source"
        );
    }

    #[test]
    fn shared_clone_rejects_nonlocal_sources_before_creating_destination() {
        let temp = TempRepository::new();
        for source in [
            "https://example.invalid/repo.git",
            "file:///missing/repo.git",
        ] {
            let target = temp.path.join("clone");
            let error = Repository::clone_from(
                source,
                &target,
                CloneMode::Shared,
                false,
                &CancellationToken::default(),
            )
            .err()
            .unwrap();
            assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
            assert!(error.to_string().contains("local repository"));
            assert!(!target.exists());
        }
    }

    #[test]
    fn cancels_clone_while_local_server_is_blocked() {
        let temp = TempRepository::new();
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let address = listener.local_addr().unwrap();
        let (ready_sender, ready_receiver) = std::sync::mpsc::channel();
        let (stop_sender, stop_receiver) = std::sync::mpsc::channel();
        let server = thread::spawn(move || {
            listener.set_nonblocking(true).unwrap();
            let deadline = std::time::Instant::now() + Duration::from_secs(30);
            while std::time::Instant::now() < deadline {
                match listener.accept() {
                    Ok((stream, _)) => {
                        ready_sender.send(()).unwrap();
                        let _ = stop_receiver.recv_timeout(Duration::from_secs(30));
                        drop(stream);
                        return;
                    }
                    Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                        if stop_receiver.try_recv().is_ok() {
                            return;
                        }
                        thread::sleep(Duration::from_millis(25));
                    }
                    Err(error) => panic!("local clone server failed: {error}"),
                }
            }
        });
        let target = temp.path.join("clone");
        let cancellation = CancellationToken::default();
        let clone_cancellation = cancellation.clone();
        let clone = thread::spawn(move || {
            Repository::clone_from(
                &format!("http://{address}/repository.git"),
                target,
                CloneMode::Standard,
                false,
                &clone_cancellation,
            )
        });
        let server_started = ready_receiver.recv_timeout(Duration::from_secs(20)).is_ok();
        let started = std::time::Instant::now();
        cancellation.cancel();
        let result = clone.join().unwrap();
        let elapsed = started.elapsed();
        let _ = stop_sender.send(());
        server.join().unwrap();
        assert!(
            server_started,
            "the local clone server received no connection"
        );
        assert_eq!(result.err().unwrap().kind(), io::ErrorKind::Interrupted);
        assert!(
            elapsed < Duration::from_secs(5),
            "clone cancellation took {elapsed:?}; expected under 5 seconds"
        );
    }

    #[test]
    fn parses_porcelain_v2_status_records_and_renames() {
        let (_, statuses, _) = parse_status_v2(
            b"# branch.head main\0\
              1 .M N... 100644 100644 100644 0000000000000000000000000000000000000000 0000000000000000000000000000000000000000 file with space.txt\0\
              ? new.txt\0\
              2 R. N... 100644 100644 100644 0000000000000000000000000000000000000000 0000000000000000000000000000000000000000 R100 renamed name.txt\0\
              old name.txt\0",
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
    fn submodule_status_preserves_gitlinks_for_renames_deletions_and_conflicts() {
        let (_, statuses, _) = parse_status_v2(
            b"# branch.head main\0\
              1 .M S.MU 160000 160000 160000 aaaa bbbb module\0\
              1 D. N... 160000 000000 000000 aaaa bbbb deleted\0\
              2 R. N... 160000 160000 160000 aaaa bbbb R100 renamed\0old\0\
              u UU N... 160000 160000 160000 160000 aaaa bbbb cccc conflicted\0\
              1 .M N... 100644 100644 100644 aaaa bbbb plain.txt\0",
        )
        .unwrap();
        assert!(statuses[..4].iter().all(|status| status.is_submodule));
        assert!(!statuses[4].is_submodule);
        assert!(statuses[3].is_unmerged());
    }

    #[test]
    fn committed_browser_expands_initialized_submodule_snapshots() {
        let source = TempRepository::new();
        source.git(["init", "-q"]);
        source.configure_identity();
        fs::write(source.path.join("tracked.txt"), "module contents\n").unwrap();
        source.git(["add", "tracked.txt"]);
        source.git(["commit", "-qm", "module initial"]);

        let temp = TempRepository::new();
        temp.git(["init", "-q"]);
        temp.configure_identity();
        let module = "nested/module";
        temp.git([
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "add",
            "--",
            source.path.to_str().unwrap(),
            module,
        ]);
        temp.git(["commit", "-qm", "add submodule"]);

        let repository = Repository::open(&temp.path).unwrap();
        let entries = repository.tree_entries_with_submodules("HEAD").unwrap();
        let gitlink = entries
            .iter()
            .find(|entry| entry.path == Path::new(module))
            .unwrap();
        assert!(gitlink.is_submodule);
        assert_eq!(gitlink.repository_root, temp.path);

        let nested_file = entries
            .iter()
            .find(|entry| entry.path == Path::new(module).join("tracked.txt"))
            .unwrap();
        assert!(!nested_file.is_submodule);
        assert_eq!(nested_file.repository_path, Path::new("tracked.txt"));
        assert_eq!(
            nested_file.repository_root.canonicalize().unwrap(),
            temp.path.join(module).canonicalize().unwrap()
        );
        assert_eq!(
            repository
                .blob_contents(&nested_file.object_id)
                .unwrap_err()
                .kind(),
            io::ErrorKind::Other
        );
        assert_eq!(
            Repository::open(&nested_file.repository_root)
                .unwrap()
                .blob_contents(&nested_file.object_id)
                .unwrap(),
            b"module contents\n"
        );

        fs::write(
            temp.path.join(module).join("untracked.txt"),
            "nested working file\n",
        )
        .unwrap();
        let working = repository
            .working_tree_files_with_submodules()
            .unwrap()
            .into_iter()
            .find(|entry| entry.path == Path::new(module).join("untracked.txt"))
            .unwrap();
        assert_eq!(working.repository_path, Path::new("untracked.txt"));
        assert_eq!(
            working.repository_root.canonicalize().unwrap(),
            temp.path.join(module).canonicalize().unwrap()
        );
    }

    #[test]
    fn submodule_diffs_opening_and_whole_path_staging_preserve_nested_work() {
        let source = TempRepository::new();
        source.git(["init", "-q"]);
        source.configure_identity();
        fs::write(source.path.join("tracked.txt"), "initial\n").unwrap();
        source.git(["add", "tracked.txt"]);
        source.git(["commit", "-qm", "module initial"]);
        let temp = TempRepository::new();
        temp.git(["init", "-q"]);
        temp.configure_identity();
        let module = "module [one]";
        temp.git([
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "add",
            "--",
            source.path.to_str().unwrap(),
            module,
        ]);
        let repository = Repository::open(&temp.path).unwrap();
        assert!(
            repository
                .status()
                .unwrap()
                .iter()
                .any(|status| status.path == Path::new(module) && status.is_submodule)
        );
        assert!(
            repository
                .apply_diff_hunk(module, 0, true)
                .unwrap_err()
                .to_string()
                .contains("as a whole")
        );
        temp.git(["commit", "-qm", "add submodule"]);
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
        fs::write(
            temp.path.join(module).join("tracked.txt"),
            "keep local edit\n",
        )
        .unwrap();
        let before = repository.status().unwrap();
        assert!(before[0].is_submodule && before[0].is_unstaged());
        assert!(
            repository
                .diff(module, false)
                .unwrap()
                .contains("module update")
        );
        let nested = repository.open_submodule(module).unwrap();
        assert_eq!(
            nested.root().canonicalize().unwrap(),
            temp.path.join(module).canonicalize().unwrap()
        );
        let nested_before = nested.status().unwrap();
        for result in [
            repository.apply_diff_hunk(module, 0, false),
            repository.apply_diff_line(module, 0, "-Subproject commit old", false),
            repository.revert_diff_line(module, 0, "+Subproject commit new"),
            repository
                .revert_diff_hunk_with_undo(module, 0, "", DiffOptions::default())
                .map(|_| ()),
        ] {
            assert!(result.unwrap_err().to_string().contains("as a whole"));
        }
        assert_eq!(repository.status().unwrap(), before);
        repository.stage(module).unwrap();
        assert!(repository.status().unwrap()[0].is_staged());
        assert!(
            repository
                .diff(module, true)
                .unwrap()
                .contains("module update")
        );
        for result in [
            repository.apply_diff_hunk(module, 0, true),
            repository.apply_diff_line(module, 0, "+Subproject commit new", true),
        ] {
            assert!(result.unwrap_err().to_string().contains("as a whole"));
        }
        repository.unstage(module).unwrap();
        assert_eq!(repository.status().unwrap(), before);
        temp.git([
            "--literal-pathspecs",
            "update-index",
            "--force-remove",
            "--",
            module,
        ]);
        assert!(
            repository
                .apply_diff_hunk(module, 0, true)
                .unwrap_err()
                .to_string()
                .contains("as a whole")
        );
        repository.unstage(module).unwrap();
        assert_eq!(repository.status().unwrap(), before);
        assert_eq!(nested.status().unwrap(), nested_before);
        assert_eq!(
            fs::read_to_string(temp.path.join(module).join("tracked.txt")).unwrap(),
            "keep local edit\n"
        );
        temp.git(["submodule", "deinit", "-f", "--", module]);
        assert!(
            repository
                .open_submodule(module)
                .err()
                .unwrap()
                .to_string()
                .contains("not initialized")
        );
        assert!(repository.open_submodule("../outside").is_err());
    }

    #[test]
    fn submodule_conflicts_record_selected_commits_without_touching_nested_work() {
        fn restore_stages(repository: &Repository, path: &str, stages: &[&UnmergedStage]) {
            let mut input = format!("0 {}\t{path}\0", "0".repeat(stages[0].object_id.len()));
            for entry in stages {
                input.push_str(&format!(
                    "{} {} {}\t{path}\0",
                    entry.mode, entry.object_id, entry.stage as char
                ));
            }
            let mut child = git_command()
                .args(["update-index", "-z", "--index-info"])
                .current_dir(repository.root())
                .stdin(Stdio::piped())
                .spawn()
                .unwrap();
            child
                .stdin
                .take()
                .unwrap()
                .write_all(input.as_bytes())
                .unwrap();
            checked_output(
                child.wait_with_output().unwrap(),
                "restore conflict fixture",
            )
            .unwrap();
        }

        let source = TempRepository::new();
        source.git(["init", "-q"]);
        source.configure_identity();
        fs::write(source.path.join("tracked.txt"), "base\n").unwrap();
        source.git(["add", "tracked.txt"]);
        source.git(["commit", "-qm", "module base"]);
        let temp = TempRepository::new();
        temp.git(["init", "-q"]);
        temp.configure_identity();
        let module = "module, [one]";
        temp.git([
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "add",
            "--",
            source.path.to_str().unwrap(),
            module,
        ]);
        temp.git(["commit", "-qm", "parent base"]);
        let repository = Repository::open(&temp.path).unwrap();
        let main = repository.head_label().unwrap();
        temp.git(["branch", "parent-theirs"]);
        let nested = repository.open_submodule(module).unwrap();
        let base = nested.recent_commits(1).unwrap().remove(0).hash;
        temp.git(["-C", module, "switch", "-q", "-c", "module-ours"]);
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
            "module ours",
        ]);
        let ours = nested.recent_commits(1).unwrap().remove(0).hash;
        repository.stage(module).unwrap();
        temp.git(["commit", "-qm", "parent ours"]);
        temp.git(["switch", "-q", "parent-theirs"]);
        temp.git(["-C", module, "switch", "-q", "-c", "module-theirs", &base]);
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
            "module theirs",
        ]);
        let theirs = nested.recent_commits(1).unwrap().remove(0).hash;
        repository.stage(module).unwrap();
        temp.git(["commit", "-qm", "parent theirs"]);
        temp.git(["switch", "-q", &main]);
        assert_eq!(
            repository.merge_branch("parent-theirs").unwrap(),
            MergeResult::Conflicts
        );
        temp.git(["-C", module, "switch", "-q", "module-theirs"]);
        fs::write(
            temp.path.join(module).join("tracked.txt"),
            "keep local edit\n",
        )
        .unwrap();
        let stages = repository.unmerged_stage_modes(Path::new(module)).unwrap();
        assert_eq!(stages.len(), 3);
        assert!(
            repository
                .run_merge_tool(module)
                .unwrap_err()
                .to_string()
                .contains("submodule conflicts")
        );
        let all: Vec<_> = stages.iter().collect();
        let before = nested.status().unwrap();
        for (side, expected) in [(ConflictSide::Ours, &ours), (ConflictSide::Theirs, &theirs)] {
            restore_stages(&repository, module, &all);
            if side == ConflictSide::Ours {
                repository.resolve_submodule_conflict(module, side).unwrap();
            } else {
                repository.resolve_conflict(module, side).unwrap();
            }
            assert!(
                repository
                    .unmerged_stage_modes(Path::new(module))
                    .unwrap()
                    .is_empty()
            );
            let index = repository
                .git_output(["--literal-pathspecs", "ls-files", "--stage", "--", module])
                .unwrap();
            assert!(
                String::from_utf8(index.stdout)
                    .unwrap()
                    .starts_with(&format!("160000 {expected} 0\t"))
            );
            assert_eq!(nested.recent_commits(1).unwrap()[0].hash, theirs);
            assert_eq!(nested.status().unwrap(), before);
        }
        let deleted: Vec<_> = all
            .iter()
            .copied()
            .filter(|entry| entry.stage != b'3')
            .collect();
        restore_stages(&repository, module, &deleted);
        repository
            .resolve_submodule_conflict(module, ConflictSide::Theirs)
            .unwrap();
        assert!(
            repository
                .git_output(["--literal-pathspecs", "ls-files", "--stage", "--", module])
                .unwrap()
                .stdout
                .is_empty()
        );
        assert_eq!(nested.status().unwrap(), before);
        assert_eq!(nested.recent_commits(1).unwrap()[0].hash, theirs);
        assert_eq!(
            fs::read_to_string(temp.path.join(module).join("tracked.txt")).unwrap(),
            "keep local edit\n"
        );

        let blob = repository
            .git_output(["rev-parse", "HEAD:.gitmodules"])
            .unwrap();
        let regular = UnmergedStage {
            stage: b'2',
            mode: "100644".to_owned(),
            object_id: String::from_utf8(blob.stdout).unwrap().trim().to_owned(),
        };
        restore_stages(&repository, module, &[&stages[0], &regular, &stages[2]]);
        let before_index = fs::read(repository.git_dir.join("index")).unwrap();
        for side in [ConflictSide::Ours, ConflictSide::Theirs] {
            assert!(
                repository
                    .resolve_conflict(module, side)
                    .unwrap_err()
                    .to_string()
                    .contains("manual Git resolution")
            );
            assert_eq!(
                fs::read(repository.git_dir.join("index")).unwrap(),
                before_index
            );
            assert_eq!(nested.status().unwrap(), before);
        }
        let regular_stages: Vec<_> = (b'1'..=b'3')
            .map(|stage| UnmergedStage {
                stage,
                mode: regular.mode.clone(),
                object_id: regular.object_id.clone(),
            })
            .collect();
        let regular_refs: Vec<_> = regular_stages.iter().collect();
        restore_stages(&repository, "regular.txt", &regular_refs);
        fs::write(temp.path.join("regular.txt"), "keep regular local edit\n").unwrap();
        let before_index = fs::read(repository.git_dir.join("index")).unwrap();
        assert!(
            repository
                .resolve_submodule_conflict("regular.txt", ConflictSide::Theirs)
                .unwrap_err()
                .to_string()
                .contains("changed to a file conflict")
        );
        assert_eq!(
            fs::read(repository.git_dir.join("index")).unwrap(),
            before_index
        );
        assert_eq!(
            fs::read_to_string(temp.path.join("regular.txt")).unwrap(),
            "keep regular local edit\n"
        );
    }

    #[test]
    fn recognizes_supported_ado_remotes_and_ignores_other_hosts() {
        assert_eq!(
            story_id_from_branch("t/191750-finalreserves"),
            Some("191750".to_owned())
        );
        assert_eq!(story_id_from_branch("bug/123_fix"), Some("123".to_owned()));
        assert_eq!(story_id_from_branch("t/0191750-fix"), None);
        assert_eq!(story_id_from_branch("feature/191750"), None);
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
        assert_eq!(
            repository.ado_repository_web_url().unwrap(),
            Some("https://dev.azure.com/example-org/Project/_git/repository".to_owned())
        );
        assert_eq!(
            ado_repository_web_url_from_remote(
                "https://user@example-org.visualstudio.com/DefaultCollection/My%20Project/_git/repo.git/"
            ),
            Some("https://dev.azure.com/example-org/My%20Project/_git/repo".to_owned())
        );
        assert_eq!(
            ado_repository_web_url_from_remote(
                "ssh://git@ssh.dev.azure.com:22/v3/example-org/Project/repo"
            ),
            Some("https://dev.azure.com/example-org/Project/_git/repo".to_owned())
        );
        assert_eq!(
            ado_repository_web_url_from_remote("https://github.com/example/repository.git"),
            None
        );
    }

    #[test]
    fn parses_ado_story_details_in_shared_core() {
        let response = r#"{"id":191750,"fields":{"System.Title":"Fix totals","System.State":"Active","System.Description":"<p>Details.</p>","Microsoft.VSTS.Common.AcceptanceCriteria":"<ul><li>Match.</li></ul>"}}"#;
        let details =
            parse_story_details_json(response, "191750", "https://dev.azure.com/example-org")
                .unwrap();
        assert_eq!(details.title, "Fix totals");
        assert!(details.description.contains("Details."));
        assert!(details.description.contains("Acceptance criteria"));
        assert!(
            parse_story_details_json(response, "191751", "https://dev.azure.com/example-org")
                .is_err()
        );
    }

    #[cfg(windows)]
    #[test]
    fn fetch_story_details_uses_injected_azure_cli_command() {
        let temp = TempRepository::new();
        let script = temp.path.join("fake-az.cmd");
        fs::write(
            &script,
            "@echo off\r\n\
             echo {\"id\":191750,\"fields\":{\"System.Title\":\"Fake title\",\"System.State\":\"Active\",\"System.Description\":\"<p>Fake details.</p>\"}}\r\n",
        )
        .unwrap();
        let details = fetch_story_details_with_command(
            "191750",
            "https://dev.azure.com/example-org",
            script.to_str().unwrap(),
        )
        .unwrap();
        assert_eq!(details.title, "Fake title");
        assert!(details.description.contains("Fake details."));
    }

    #[cfg(windows)]
    #[test]
    fn fetch_story_details_preserves_failure_diagnostics() {
        let temp = TempRepository::new();
        let script = temp.path.join("fake-az.cmd");
        fs::write(
            &script,
            "@echo off\r\necho fatal fixture failure 1>&2\r\nexit /b 7\r\n",
        )
        .unwrap();
        let error = fetch_story_details_with_command(
            "191750",
            "https://dev.azure.com/example-org",
            script.to_str().unwrap(),
        )
        .unwrap_err();
        assert!(error.contains("fatal fixture failure"));
        assert!(error.contains("Check sign-in and organization"));
    }

    #[test]
    fn fetch_story_details_rejects_shell_metacharacters_before_spawning() {
        let error = fetch_story_details_with_timeout(
            "191750&whoami",
            "https://dev.azure.com/example-org",
            "unused",
            Duration::from_millis(10),
        )
        .unwrap_err();
        assert!(error.contains("digits only"));
        let error = fetch_story_details_with_timeout(
            "191750",
            "https://dev.azure.com/example&whoami",
            "unused",
            Duration::from_millis(10),
        )
        .unwrap_err();
        assert!(error.contains("Invalid Azure DevOps organization"));
    }

    #[cfg(windows)]
    #[test]
    fn fetch_story_details_times_out_injected_command() {
        let temp = TempRepository::new();
        let script = temp.path.join("fake-az.cmd");
        let pid_file = temp.path.join("child.pid");
        fs::write(
            &script,
            format!(
                "@echo off\r\npowershell -NoProfile -Command \"Set-Content -LiteralPath '{}' -Value $PID; Start-Sleep -Seconds 30\"\r\n",
                pid_file.display()
            ),
        )
        .unwrap();
        let started = std::time::Instant::now();
        let error = fetch_story_details_with_timeout(
            "191750",
            "https://dev.azure.com/example-org",
            script.to_str().unwrap(),
            Duration::from_secs(2),
        )
        .unwrap_err();
        assert!(error.contains("timed out"));
        assert!(started.elapsed() < Duration::from_secs(5));
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        let pid = loop {
            if let Ok(pid) = fs::read_to_string(&pid_file)
                .unwrap_or_default()
                .trim()
                .parse::<u32>()
            {
                break pid;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "child PID file was not written"
            );
            std::thread::sleep(Duration::from_millis(25));
        };
        let output = background_command("tasklist")
            .args(["/FI", &format!("PID eq {pid}"), "/FO", "CSV", "/NH"])
            .output()
            .unwrap();
        let output = String::from_utf8_lossy(&output.stdout);
        let running = output.lines().any(|line| {
            line.split(',')
                .nth(1)
                .is_some_and(|column| column.trim_matches('"') == pid.to_string())
        });
        assert!(
            !running,
            "timed-out Azure CLI child process {pid} is still running"
        );
    }

    #[test]
    fn parses_default_ado_organization_in_shared_core() {
        assert_eq!(
            parse_default_ado_organization(
                "[defaults]\norganization = https://dev.azure.com/example-org/\n"
            )
            .as_deref(),
            Some("https://dev.azure.com/example-org")
        );
        assert_eq!(
            parse_default_ado_organization(
                "organization = https://evil&whoami/.visualstudio.com\n"
            ),
            None
        );
    }

    #[test]
    fn decodes_azure_cli_output_with_utf8_first_fallback() {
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
    fn azure_cli_path_override_requires_an_existing_file() {
        let temp = TempRepository::new();
        let override_path = temp.path.join("az-custom.cmd");
        fs::write(&override_path, "@echo off\r\n").unwrap();
        assert_eq!(
            azure_cli_program_from(Some(override_path.clone()), None),
            override_path.to_string_lossy()
        );
        assert_eq!(
            azure_cli_program_from(Some(temp.path.join("missing")), None),
            "az"
        );
        let bin = temp.path.join("Azure CLI");
        fs::create_dir_all(&bin).unwrap();
        let path_az = bin.join("az.cmd");
        fs::write(&path_az, "@echo off\r\n").unwrap();
        let search_path = std::env::join_paths([temp.path.join("empty"), bin.clone()]).unwrap();
        assert_eq!(
            azure_cli_program_from_search_path(None, None, Some(&search_path)),
            path_az.to_string_lossy()
        );
    }

    #[test]
    fn classifies_staged_and_unstaged_changes() {
        let (_, statuses, _) = parse_status_v2(
            b"# branch.head main\0\
              1 M. N... 100644 100644 100644 0000000000000000000000000000000000000000 0000000000000000000000000000000000000000 staged.txt\0\
              1 .M N... 100644 100644 100644 0000000000000000000000000000000000000000 0000000000000000000000000000000000000000 unstaged.txt\0\
              1 MM N... 100644 100644 100644 0000000000000000000000000000000000000000 0000000000000000000000000000000000000000 both.txt\0\
              ? new.txt\0",
        )
        .unwrap();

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
        temp.configure_identity();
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
    fn legacy_diff_previews_decode_payloads_but_preserve_paths_index_and_worktree() {
        let temp = TempRepository::new();
        temp.git(["init", "-q"]);
        temp.configure_identity();
        temp.git(["config", "core.autocrlf", "false"]);
        temp.git(["config", "core.quotepath", "false"]);
        temp.git(["config", "gui.textconv", "false"]);
        temp.git(["config", "gui.encoding", "UTF-8"]);
        fs::write(
            temp.path.join(".gitattributes"),
            "*.txt encoding=windows-1252\n*.he encoding=CP1255\n",
        )
        .unwrap();
        let path = "caf\u{e9} [file].txt";
        fs::write(temp.path.join(path), b"caf\xe9\n").unwrap();
        temp.git(["add", ".gitattributes", path]);
        temp.git(["commit", "-qm", "base"]);
        let repository = Repository::open(&temp.path).unwrap();
        let index = repository
            .git_output(["ls-files", "--stage", "-z"])
            .unwrap()
            .stdout;
        fs::write(temp.path.join(path), b"caf\xe9\nprix \x80\n").unwrap();
        assert_eq!(repository.diff_encoding(path).unwrap(), "windows-1252");
        let diff = repository.diff(path, false).unwrap();
        assert!(
            diff.contains(path),
            "Git's UTF-8 path headers must not be decoded as windows-1252"
        );
        assert!(diff.contains(" caf\u{e9}") && diff.contains("+prix \u{20ac}"));
        for result in [
            repository.apply_diff_hunk(path, 0, false),
            repository.apply_diff_line(path, 0, "+prix \u{20ac}", false),
            repository.revert_diff_line(path, 0, "+prix \u{20ac}"),
            repository
                .revert_diff_hunk_with_undo(
                    path,
                    0,
                    &diff_hunk_patch(&diff, 0).unwrap(),
                    DiffOptions::default(),
                )
                .map(|_| ()),
        ] {
            assert!(result.unwrap_err().to_string().contains("read-only"));
        }
        assert_eq!(
            repository
                .git_output(["ls-files", "--stage", "-z"])
                .unwrap()
                .stdout,
            index
        );
        assert_eq!(
            fs::read(temp.path.join(path)).unwrap(),
            b"caf\xe9\nprix \x80\n"
        );
        assert!(
            repository
                .diff_with_encoding(path, false, DiffOptions::default(), Some("UTF-8"))
                .unwrap_err()
                .to_string()
                .contains("not valid UTF-8")
        );
        assert!(
            repository
                .diff_with_encoding(path, false, DiffOptions::default(), Some("ISO-8859-1"))
                .unwrap()
                .contains("+prix \u{20ac}")
        );
        repository.stage(path).unwrap();
        assert_eq!(
            repository
                .git_output(["show", &format!(":{path}")])
                .unwrap()
                .stdout,
            b"caf\xe9\nprix \x80\n"
        );
        assert!(
            repository
                .diff(path, true)
                .unwrap()
                .contains("+prix \u{20ac}")
        );
        assert!(
            repository
                .apply_diff_hunk(path, 0, true)
                .unwrap_err()
                .to_string()
                .contains("read-only")
        );
        assert!(
            repository
                .apply_diff_line(path, 0, "+prix \u{20ac}", true)
                .unwrap_err()
                .to_string()
                .contains("read-only")
        );
        repository.unstage(path).unwrap();
        assert_eq!(
            repository
                .git_output(["ls-files", "--stage", "-z"])
                .unwrap()
                .stdout,
            index
        );

        fs::write(temp.path.join("hebrew.he"), b"\xf9\xec\xe5\xed\n").unwrap();
        assert_eq!(
            repository.diff_encoding("hebrew.he").unwrap(),
            "windows-1255"
        );
        assert!(
            repository
                .untracked_diff("hebrew.he")
                .unwrap()
                .contains("+\u{5e9}\u{5dc}\u{5d5}\u{5dd}")
        );
        assert!(
            repository
                .apply_diff_hunk("hebrew.he", 0, false)
                .unwrap_err()
                .to_string()
                .contains("read-only")
        );
    }

    #[test]
    fn legacy_diff_encoding_resolution_reports_invalid_labels_and_malformed_sequences() {
        let temp = TempRepository::new();
        temp.git(["init", "-q"]);
        temp.git(["config", "core.autocrlf", "false"]);
        temp.git(["config", "gui.textconv", "false"]);
        temp.git(["config", "gui.encoding", "cp1252"]);
        fs::write(temp.path.join("legacy.txt"), b"caf\xe9\n").unwrap();
        let repository = Repository::open(&temp.path).unwrap();
        assert!(
            repository
                .untracked_diff("legacy.txt")
                .unwrap()
                .contains("+caf\u{e9}")
        );
        fs::write(
            temp.path.join(".gitattributes"),
            "*.he encoding=windows-1255\n",
        )
        .unwrap();
        temp.git(["config", "gui.encoding", "not-an-encoding"]);
        assert_eq!(
            repository.diff_encoding("override.he").unwrap(),
            "windows-1255"
        );
        assert!(
            repository
                .untracked_diff("legacy.txt")
                .unwrap_err()
                .to_string()
                .contains("Unsupported diff encoding")
        );
        for encoding in ["UTF-16LE", "ISO-2022-JP"] {
            temp.git(["config", "gui.encoding", encoding]);
            assert!(
                repository
                    .untracked_diff("legacy.txt")
                    .unwrap_err()
                    .to_string()
                    .contains("not ASCII-compatible")
            );
        }
        temp.git(["config", "gui.encoding", "Shift_JIS"]);
        fs::write(temp.path.join("legacy.txt"), b"truncated \x82\n").unwrap();
        assert!(
            repository
                .untracked_diff("legacy.txt")
                .unwrap_err()
                .to_string()
                .contains("invalid Shift_JIS")
        );
        assert_eq!(
            fs::read(temp.path.join("legacy.txt")).unwrap(),
            b"truncated \x82\n"
        );
    }

    #[test]
    fn ascii_encoding_attributes_resolve_to_utf8_for_partial_edits() {
        let temp = TempRepository::new();
        temp.git(["init", "-q"]);
        temp.configure_identity();
        temp.git(["config", "core.autocrlf", "false"]);
        temp.git(["config", "gui.textconv", "false"]);
        fs::write(
            temp.path.join(".gitattributes"),
            "*.txt encoding=US-ASCII\n",
        )
        .unwrap();
        fs::write(temp.path.join("modified.txt"), "base\n").unwrap();
        temp.git(["add", ".gitattributes", "modified.txt"]);
        temp.git(["commit", "-qm", "base"]);
        fs::write(
            temp.path.join("modified.txt"),
            "base\nUnicode bullet: \u{2022}\n",
        )
        .unwrap();

        let repository = Repository::open(&temp.path).unwrap();
        assert_eq!(repository.diff_encoding("modified.txt").unwrap(), "UTF-8");
        assert_eq!(
            repository
                .diff_encoding_with_override("modified.txt", Some("ascii"))
                .unwrap(),
            "UTF-8"
        );
        assert!(
            repository
                .diff("modified.txt", false)
                .unwrap()
                .contains("+Unicode bullet: \u{2022}")
        );
        repository
            .apply_diff_hunk("modified.txt", 0, false)
            .unwrap();
        assert_eq!(
            repository
                .status()
                .unwrap()
                .iter()
                .find(|status| status.path == std::path::Path::new("modified.txt"))
                .unwrap()
                .index_status,
            'M'
        );
    }

    #[test]
    fn aspell_pipe_parser_maps_unicode_offsets_suggestions_and_unknown_words() {
        let response = b"@(#) Aspell 0.60.8\n& Ths 1 1: This, Thus\n& teh 1 8: the, ten\n# caf\xc3\xa9 12\n\n# helo 1\n\n";
        let checked = [(1, "Ths is teh café"), (4, "helo world")];
        let issues = parse_aspell_output(response, &checked).unwrap();
        assert_eq!(
            issues,
            vec![
                SpellCheckIssue {
                    line: 1,
                    word: "Ths".to_owned(),
                    character_offset: 1,
                    suggestions: vec!["This".to_owned(), "Thus".to_owned()],
                },
                SpellCheckIssue {
                    line: 1,
                    word: "teh".to_owned(),
                    character_offset: 8,
                    suggestions: vec!["the".to_owned(), "ten".to_owned()],
                },
                SpellCheckIssue {
                    line: 1,
                    word: "café".to_owned(),
                    character_offset: 12,
                    suggestions: Vec::new(),
                },
                SpellCheckIssue {
                    line: 4,
                    word: "helo".to_owned(),
                    character_offset: 1,
                    suggestions: Vec::new(),
                },
            ]
        );
        assert!(parse_aspell_output(b"unexpected response\n", &checked).is_err());
        assert!(parse_aspell_output(b"@(#) Aspell 0.60.8\n& bad\n\n", &checked).is_err());
    }

    #[test]
    fn commit_message_cleanup_preserves_comments_and_scissor_headers() {
        let message = "\nSubject  \n\n\n# user comment\t\nscissors header  \n\
                       # ------------------------ >8 ------------------------  \nbody\t\n\n";
        assert_eq!(
            clean_commit_message(message),
            "Subject\n\n# user comment\nscissors header\n\
             # ------------------------ >8 ------------------------\nbody"
        );
    }

    #[test]
    fn amend_leave_hook_temporary_message_is_removed() {
        let temp = TempRepository::new();
        temp.git(["init", "-q"]);
        let hook = temp
            .path
            .join(".git")
            .join("hooks")
            .join("prepare-commit-msg");
        fs::write(&hook, "#!/bin/sh\nprintf '\\nhook addition\\n' >> \"$1\"\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
        }
        let repository = Repository::open(&temp.path).unwrap();
        assert_eq!(
            repository
                .prepared_commit_message_after_amend("subject")
                .unwrap()
                .as_deref(),
            Some("subject\nhook addition")
        );
        assert!(!temp.path.join(".git").join("PREPARE_COMMIT_MSG").exists());
    }

    #[test]
    fn commit_comment_prefix_prefers_commentstring_then_char_and_defaults() {
        let temp = TempRepository::new();
        temp.git(["init", "-q"]);
        let repository = Repository::open(&temp.path).unwrap();
        assert_eq!(repository.commit_comment_prefix().unwrap(), "#");
        temp.git(["config", "core.commentchar", ";"]);
        assert_eq!(repository.commit_comment_prefix().unwrap(), ";");
        temp.git(["config", "core.commentstring", ";;"]);
        assert_eq!(repository.commit_comment_prefix().unwrap(), ";;");
    }

    #[cfg(windows)]
    #[test]
    fn spellcheck_starts_configured_aspell_pipe_and_parses_its_output() {
        let temp = TempRepository::new();
        temp.git(["init", "-q"]);
        let recorder = temp.path.join("aspell-recorder.cmd");
        let arguments = temp.path.join("aspell-arguments.txt");
        fs::write(
            &recorder,
            "@echo off\r\n>\"%~dp0aspell-arguments.txt\" echo %*\r\n\
             echo @(#) Aspell 0.60.8\r\n\
             echo ^& teh 1 5: the, ten\r\n\
             echo.\r\n",
        )
        .unwrap();
        temp.git(["config", "gui.spellingdictionary", "en_US"]);
        let repository = Repository::open(&temp.path).unwrap();
        let issues = repository
            .spellcheck_commit_message_with_program(
                "Fix teh\n\nSigned-off-by: Developer <dev@example.invalid>\n",
                recorder.as_os_str(),
            )
            .unwrap();
        assert_eq!(
            fs::read_to_string(arguments).unwrap().trim(),
            "\"--encoding=utf-8\" \"--master=en_US\" pipe"
        );
        assert_eq!(issues[0].word, "teh");
        assert_eq!(issues[0].line, 1);
        assert_eq!(issues[0].suggestions, ["the", "ten"]);
    }

    #[test]
    fn spelling_replacements_are_unicode_aware_line_local_and_reject_stale_offsets() {
        let message = "Fix teh café\nsecond teh line\n";
        let issue = SpellCheckIssue {
            line: 1,
            word: "teh".to_owned(),
            character_offset: 5,
            suggestions: vec!["the".to_owned()],
        };
        assert_eq!(
            replace_spelling_issue(message, &issue, "the").unwrap(),
            "Fix the café\nsecond teh line\n"
        );
        let stale = SpellCheckIssue {
            word: "missing".to_owned(),
            ..issue
        };
        assert!(replace_spelling_issue(message, &stale, "found").is_err());
    }

    #[test]
    fn legacy_diff_decoder_preserves_utf8_headers_and_decodes_hunk_function_context() {
        let bytes = b"diff --git a/caf\xc3\xa9.txt b/caf\xc3\xa9.txt\n--- a/caf\xc3\xa9.txt\n+++ b/caf\xc3\xa9.txt\n@@ -1 +1 @@ caf\xe9\n-caf\xe9\n+prix \x80\n\\ No newline at end of file\n";
        let diff = decode_file_diff_output(bytes.to_vec(), encoding_rs::WINDOWS_1252).unwrap();
        assert!(diff.starts_with("diff --git a/caf\u{e9}.txt b/caf\u{e9}.txt\n"));
        assert!(diff.contains("@@ -1 +1 @@ caf\u{e9}\n-caf\u{e9}\n+prix \u{20ac}\n"));
        assert!(diff.ends_with("\\ No newline at end of file\n"));
    }

    #[test]
    fn commit_diff_requests_utf8_metadata_even_with_legacy_log_output_configuration() {
        let temp = TempRepository::new();
        temp.git(["init", "-q"]);
        temp.configure_identity();
        temp.git(["config", "core.autocrlf", "false"]);
        temp.git(["config", "gui.textconv", "false"]);
        temp.git(["config", "i18n.commitEncoding", "ISO-8859-1"]);
        temp.git(["config", "i18n.logOutputEncoding", "ISO-8859-1"]);
        fs::write(temp.path.join(".git/message"), b"caf\xe9\n").unwrap();
        fs::write(temp.path.join("tracked.txt"), "valid UTF-8 content\n").unwrap();
        temp.git(["add", "tracked.txt"]);
        temp.git(["commit", "-q", "-F", ".git/message"]);
        let repository = Repository::open(&temp.path).unwrap();
        let head = repository.git_output(["rev-parse", "HEAD"]).unwrap();
        let diff = repository
            .commit_diff(String::from_utf8(head.stdout).unwrap().trim())
            .unwrap();
        assert!(diff.contains("caf\u{e9}"));
        assert!(diff.contains("+valid UTF-8 content"));
    }

    #[test]
    fn revision_summary_resolves_branch_and_annotated_tag_to_commit_metadata() {
        let temp = TempRepository::new();
        temp.git(["init", "-q"]);
        temp.configure_identity();
        temp.git(["commit", "--allow-empty", "-qm", "summary subject"]);
        temp.git(["branch", "topic"]);
        temp.git(["tag", "-a", "release", "-m", "release annotation"]);
        let repository = Repository::open(&temp.path).unwrap();

        let branch = repository.revision_summary("refs/heads/topic").unwrap();
        let tag = repository.revision_summary("refs/tags/release").unwrap();

        assert_eq!(branch.hash, tag.hash);
        assert_eq!(branch.subject, "summary subject");
        assert_eq!(tag.author, "Rust Git GUI Test");
        assert!(repository.revision_summary("--help").is_err());
    }

    #[test]
    fn non_utf8_diffs_refuse_partial_edits_without_changing_index_or_worktree_bytes() {
        let temp = TempRepository::new();
        temp.git(["init", "-q"]);
        temp.configure_identity();
        temp.git(["config", "core.autocrlf", "false"]);
        temp.git(["config", "gui.textconv", "false"]);
        temp.git(["commit", "--allow-empty", "-qm", "base"]);
        let repository = Repository::open(&temp.path).unwrap();
        let path = "legacy [file].txt";
        let original = b"caf\xe9\n";
        fs::write(temp.path.join(path), original).unwrap();
        let index = repository
            .git_output(["ls-files", "--stage", "-z"])
            .unwrap()
            .stdout;
        for result in [
            repository.apply_diff_hunk(path, 0, false),
            repository.apply_diff_line(path, 0, "+caf\u{fffd}", false),
            repository.revert_diff_line(path, 0, "+caf\u{fffd}"),
            repository
                .revert_diff_hunk_with_undo(path, 0, "stale lossy preview", DiffOptions::default())
                .map(|_| ()),
        ] {
            assert!(result.unwrap_err().to_string().contains("UTF-8"));
            assert_eq!(
                repository
                    .git_output(["ls-files", "--stage", "-z"])
                    .unwrap()
                    .stdout,
                index
            );
            assert_eq!(fs::read(temp.path.join(path)).unwrap(), original);
        }
        assert!(
            repository
                .untracked_diff(path)
                .unwrap_err()
                .to_string()
                .contains("UTF-8")
        );
        repository.stage(path).unwrap();
        assert_eq!(
            repository
                .git_output(["show", &format!(":{path}")])
                .unwrap()
                .stdout,
            original
        );
        let staged_index = repository
            .git_output(["ls-files", "--stage", "-z"])
            .unwrap()
            .stdout;
        for result in [
            repository.apply_diff_hunk(path, 0, true),
            repository.apply_diff_line(path, 0, "+caf\u{fffd}", true),
        ] {
            assert!(result.unwrap_err().to_string().contains("UTF-8"));
        }
        assert!(
            repository
                .diff(path, true)
                .unwrap_err()
                .to_string()
                .contains("UTF-8")
        );
        assert_eq!(
            repository
                .git_output(["ls-files", "--stage", "-z"])
                .unwrap()
                .stdout,
            staged_index
        );
        repository.unstage(path).unwrap();
        assert_eq!(
            repository
                .git_output(["ls-files", "--stage", "-z"])
                .unwrap()
                .stdout,
            index
        );
        assert_eq!(fs::read(temp.path.join(path)).unwrap(), original);
        temp.git(["config", "gui.textconv", "true"]);
        temp.git([
            "config",
            "diff.legacy.textconv",
            "printf 'readable UTF-8 preview\\n'; :",
        ]);
        fs::write(
            temp.path.join(".git/info/attributes"),
            "*.txt diff=legacy\n",
        )
        .unwrap();
        assert!(
            repository
                .untracked_diff(path)
                .unwrap()
                .contains("+readable UTF-8 preview")
        );
        assert!(
            repository
                .apply_diff_hunk(path, 0, false)
                .unwrap_err()
                .to_string()
                .contains("Text-converted")
        );
        temp.git(["config", "gui.textconv", "false"]);
        repository.stage(path).unwrap();
        temp.git(["commit", "-qm", "legacy file"]);
        let head = repository.git_output(["rev-parse", "HEAD"]).unwrap();
        assert!(
            repository
                .commit_diff(String::from_utf8(head.stdout).unwrap().trim())
                .unwrap_err()
                .to_string()
                .contains("UTF-8")
        );
        fs::write(temp.path.join(path), b"caf\xf1\n").unwrap();
        assert!(
            repository
                .diff(path, false)
                .unwrap_err()
                .to_string()
                .contains("UTF-8")
        );
        assert!(
            repository
                .revert_diff_line(path, 1, "+caf\u{fffd}")
                .unwrap_err()
                .to_string()
                .contains("UTF-8")
        );
        assert_eq!(fs::read(temp.path.join(path)).unwrap(), b"caf\xf1\n");
        assert_eq!(
            repository
                .git_output(["ls-files", "--stage", "-z"])
                .unwrap()
                .stdout,
            staged_index
        );
    }

    #[test]
    fn utf8_partial_edits_preserve_unicode_including_literal_replacement_characters() {
        let temp = TempRepository::new();
        temp.git(["init", "-q"]);
        temp.configure_identity();
        temp.git(["config", "core.autocrlf", "false"]);
        temp.git(["config", "gui.textconv", "false"]);
        temp.git(["commit", "--allow-empty", "-qm", "base"]);
        let repository = Repository::open(&temp.path).unwrap();
        let path = "unicode [file].txt";
        let contents = "caf\u{e9}\nliteral \u{fffd}\n";
        fs::write(temp.path.join(path), contents).unwrap();
        repository
            .apply_diff_line(path, 1, "+literal \u{fffd}", false)
            .unwrap();
        assert_eq!(
            repository
                .git_output(["show", &format!(":{path}")])
                .unwrap()
                .stdout,
            "literal \u{fffd}\n".as_bytes()
        );
        repository
            .apply_diff_line(path, 0, "+literal \u{fffd}", true)
            .unwrap();
        assert_eq!(fs::read(temp.path.join(path)).unwrap(), contents.as_bytes());
        let diff = repository.untracked_diff(path).unwrap();
        let undo = repository
            .revert_diff_hunk_with_undo(
                path,
                0,
                &diff_hunk_patch(&diff, 0).unwrap(),
                DiffOptions::default(),
            )
            .unwrap();
        assert_eq!(fs::read(temp.path.join(path)).unwrap(), b"");
        repository.undo_revert(&undo).unwrap();
        assert_eq!(fs::read(temp.path.join(path)).unwrap(), contents.as_bytes());
        assert!(
            repository
                .git_output(["ls-files", "--stage", "-z"])
                .unwrap()
                .stdout
                .is_empty()
        );
    }

    #[test]
    fn textconv_previews_are_read_only_and_disabled_conversion_uses_raw_patches() {
        let temp = TempRepository::new();
        temp.git(["init", "-q"]);
        temp.configure_identity();
        temp.git(["config", "core.autocrlf", "false"]);
        temp.git(["config", "gui.textconv", "true"]);
        temp.git([
            "config",
            "diff.preview.textconv",
            "echo invoked >> .git/textconv-runs; sed s/raw/view/g",
        ]);
        fs::write(
            temp.path.join(".gitattributes"),
            "*.conv diff=preview encoding=windows-1252\n",
        )
        .unwrap();
        let path = "converted [file].conv";
        fs::write(temp.path.join(path), "base\nraw old\n").unwrap();
        temp.git(["add", ".gitattributes", path]);
        temp.git(["commit", "-qm", "base"]);
        fs::write(temp.path.join(path), "base\nraw new\n").unwrap();
        let repository = Repository::open(&temp.path).unwrap();
        let index = repository
            .git_output(["ls-files", "--stage", "-z"])
            .unwrap()
            .stdout;
        assert!(repository.diff_uses_textconv(path).unwrap());
        assert_eq!(repository.diff_encoding(path).unwrap(), "UTF-8");
        let diff = repository.diff(path, false).unwrap();
        assert!(diff.contains("+view new") && !diff.contains("+raw new"));
        let head = repository.git_output(["rev-parse", "HEAD"]).unwrap();
        let head = String::from_utf8(head.stdout).unwrap();
        assert_eq!(
            repository
                .blame_file(head.trim(), Path::new(path))
                .unwrap()
                .last()
                .unwrap()
                .text,
            "view old"
        );
        assert!(
            repository
                .commit_diff(head.trim())
                .unwrap()
                .contains("+view old")
        );
        let new_path = "new [file].conv";
        fs::write(temp.path.join(new_path), "raw untracked\n").unwrap();
        assert!(
            repository
                .untracked_diff(new_path)
                .unwrap()
                .contains("+view untracked")
        );
        let invocations = fs::read(temp.path.join(".git/textconv-runs")).unwrap();
        for result in [
            repository.apply_diff_hunk(path, 0, false),
            repository.apply_diff_line(path, 1, "+view new", false),
            repository.revert_diff_line(path, 1, "+view new"),
            repository
                .revert_diff_hunk_with_undo(
                    path,
                    0,
                    &diff_hunk_patch(&diff, 0).unwrap(),
                    DiffOptions::default(),
                )
                .map(|_| ()),
            repository.apply_diff_hunk(new_path, 0, false),
        ] {
            assert!(result.unwrap_err().to_string().contains("Text-converted"));
        }
        assert_eq!(
            fs::read(temp.path.join(".git/textconv-runs")).unwrap(),
            invocations
        );
        assert_eq!(
            fs::read_to_string(temp.path.join(path)).unwrap(),
            "base\nraw new\n"
        );
        assert_eq!(
            repository
                .git_output(["ls-files", "--stage", "-z"])
                .unwrap()
                .stdout,
            index
        );
        repository.stage(path).unwrap();
        assert!(repository.diff(path, true).unwrap().contains("+view new"));
        for result in [
            repository.apply_diff_hunk(path, 0, true),
            repository.apply_diff_line(path, 1, "+view new", true),
        ] {
            assert!(result.unwrap_err().to_string().contains("Text-converted"));
        }
        repository.unstage(path).unwrap();

        fs::write(
            temp.path.join(".gitattributes"),
            "*.conv diff=preview encoding=UTF-8\n",
        )
        .unwrap();
        temp.git(["config", "gui.textconv", "false"]);
        fs::remove_file(temp.path.join(".git/textconv-runs")).unwrap();
        assert_eq!(
            repository
                .blame_file(head.trim(), Path::new(path))
                .unwrap()
                .last()
                .unwrap()
                .text,
            "raw old"
        );
        assert!(!repository.diff_uses_textconv(path).unwrap());
        let diff = repository.diff(path, false).unwrap();
        assert!(diff.contains("+raw new") && !diff.contains("+view new"));
        assert!(
            repository
                .untracked_diff(new_path)
                .unwrap()
                .contains("+raw untracked")
        );
        assert!(
            repository
                .commit_diff(head.trim())
                .unwrap()
                .contains("+raw old")
        );
        repository.apply_diff_hunk(path, 0, false).unwrap();
        assert_eq!(
            repository
                .git_output(["show", &format!(":{path}")])
                .unwrap()
                .stdout,
            b"base\nraw new\n"
        );
        repository.apply_diff_hunk(path, 0, true).unwrap();
        repository
            .apply_diff_line(new_path, 0, "+raw untracked", false)
            .unwrap();
        assert_eq!(
            repository
                .git_output(["show", &format!(":{new_path}")])
                .unwrap()
                .stdout,
            b"raw untracked\n"
        );
        repository
            .apply_diff_line(new_path, 0, "+raw untracked", true)
            .unwrap();
        assert_eq!(
            fs::read_to_string(temp.path.join(new_path)).unwrap(),
            "raw untracked\n"
        );
        let undo = repository
            .revert_diff_hunk_with_undo(
                path,
                0,
                &diff_hunk_patch(&diff, 0).unwrap(),
                DiffOptions::default(),
            )
            .unwrap();
        assert_eq!(
            fs::read_to_string(temp.path.join(path)).unwrap(),
            "base\nraw old\n"
        );
        repository.undo_revert(&undo).unwrap();
        assert_eq!(
            fs::read_to_string(temp.path.join(path)).unwrap(),
            "base\nraw new\n"
        );
        assert_eq!(
            repository
                .git_output(["ls-files", "--stage", "-z"])
                .unwrap()
                .stdout,
            index
        );
        assert!(!temp.path.join(".git/textconv-runs").exists());
    }

    #[test]
    fn textconv_blame_parent_navigation_maps_converted_lines_and_respects_disabled_conversion() {
        let temp = TempRepository::new();
        temp.git(["init", "-q"]);
        temp.configure_identity();
        temp.git(["config", "core.autocrlf", "false"]);
        temp.git([
            "config",
            "diff.preview.textconv",
            "sed -e s/raw/view/g -e p",
        ]);
        fs::write(temp.path.join(".gitattributes"), "*.conv diff=preview\n").unwrap();
        let old_path = "old [file].conv";
        let path = "renamed [file].conv";
        let original = (1..=12)
            .map(|line| format!("raw line {line}\n"))
            .collect::<String>();
        fs::write(temp.path.join(old_path), &original).unwrap();
        temp.git(["add", ".gitattributes", old_path]);
        temp.git(["commit", "-qm", "base"]);
        temp.git(["mv", old_path, path]);
        fs::write(
            temp.path.join(path),
            format!(
                "raw inserted\n{}",
                original.replace("raw line 6\n", "raw revised six\n")
            ),
        )
        .unwrap();
        temp.git(["add", path]);
        temp.git(["commit", "-qm", "rename and edit"]);
        let repository = Repository::open(&temp.path).unwrap();
        let head = repository.git_output(["rev-parse", "HEAD"]).unwrap();
        let head = String::from_utf8(head.stdout).unwrap();
        for enabled in [true, false] {
            temp.git([
                "config",
                "gui.textconv",
                if enabled { "true" } else { "false" },
            ]);
            let lines = repository.blame_file(head.trim(), Path::new(path)).unwrap();
            let selected = lines
                .iter()
                .rev()
                .find(|line| line.text.contains("revised six"))
                .unwrap();
            let parent = repository.blame_parent(selected).unwrap();
            assert_eq!(parent.path, Path::new(old_path));
            assert_eq!(parent.line_number, if enabled { 12 } else { 6 });
            assert_eq!(
                parent.lines[parent.line_number - 1].text,
                if enabled { "view line 6" } else { "raw line 6" }
            );
        }
    }

    #[test]
    fn textconv_detection_handles_attributes_and_invalid_configuration() {
        let temp = TempRepository::new();
        temp.git(["init", "-q"]);
        temp.git(["config", "gui.textconv", "true"]);
        fs::write(
            temp.path.join(".gitattributes"),
            "*.conv diff=preview\n*.raw -diff\n*.plain diff\n*.driver diff=set\n",
        )
        .unwrap();
        temp.git(["config", "diff.preview.textconv", "cat"]);
        let repository = Repository::open(&temp.path).unwrap();
        assert!(
            repository
                .diff_uses_textconv("file [with spaces].conv")
                .unwrap()
        );
        for path in ["file.raw", "file.plain", "file.txt"] {
            assert!(!repository.diff_uses_textconv(path).unwrap());
        }
        temp.git(["config", "diff.set.textconv", "cat"]);
        assert!(repository.diff_uses_textconv("file.driver").unwrap());
        temp.git(["config", "--unset", "diff.preview.textconv"]);
        assert!(!repository.diff_uses_textconv("file.conv").unwrap());
        temp.git(["config", "gui.textconv", "not-a-bool"]);
        assert!(
            repository
                .diff_uses_textconv("file.conv")
                .unwrap_err()
                .to_string()
                .contains("gui.textconv")
        );
        assert!(
            repository
                .diff("file.conv", false)
                .unwrap_err()
                .to_string()
                .contains("gui.textconv")
        );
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
                    whole_file: false,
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

        let whole_file = repository
            .diff_with_options(
                "tracked.txt",
                false,
                DiffOptions {
                    context_lines: 0,
                    whole_file: true,
                    ignore_whitespace: false,
                },
            )
            .unwrap();
        assert_eq!(
            whole_file
                .lines()
                .filter(|line| line.starts_with("@@ "))
                .count(),
            1
        );
        assert!(whole_file.contains(" line 1"));
        assert!(whole_file.contains(" line 12"));

        let ignore_space = repository
            .diff_with_options(
                "tracked.txt",
                false,
                DiffOptions {
                    context_lines: 0,
                    whole_file: false,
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
                    whole_file: false,
                    ignore_whitespace: true,
                },
            )
            .unwrap();
        assert!(untracked.contains("+new file"));
        assert!(temp.path.join("new.txt").exists());
    }

    #[test]
    fn configured_diff_options_are_parsed_and_reject_argument_separators() {
        assert_eq!(
            parse_config_args(r#"--word-diff --word-diff-regex="[^ ]+""#).unwrap(),
            ["--word-diff", "--word-diff-regex=[^ ]+"]
        );
        assert_eq!(
            parse_config_args(r#"--ignore-matching-lines="generated file""#).unwrap(),
            ["--ignore-matching-lines=generated file"]
        );
        assert!(parse_config_args(r#"--word-diff "unterminated"#).is_err());

        let temp = TempRepository::new();
        temp.git(["init", "-q"]);
        temp.git(["config", "gui.diffopts", "--ignore-all-space --"]);
        let repository = Repository::open(&temp.path).unwrap();
        assert!(repository.diff_option_args().is_err());
    }

    #[test]
    fn configured_diff_options_apply_to_tracked_and_untracked_previews() {
        let temp = TempRepository::new();
        temp.git(["init", "-q"]);
        temp.configure_identity();
        fs::write(temp.path.join("tracked.txt"), "a b\n").unwrap();
        temp.git(["add", "tracked.txt"]);
        temp.git(["commit", "-qm", "initial"]);
        fs::write(temp.path.join("tracked.txt"), "a    b\n").unwrap();
        fs::write(temp.path.join("new.txt"), "new file\n").unwrap();
        temp.git(["config", "gui.diffopts", "--ignore-all-space"]);
        let repository = Repository::open(&temp.path).unwrap();
        assert!(repository.diff("tracked.txt", false).unwrap().is_empty());
        assert!(
            repository
                .untracked_diff("new.txt")
                .unwrap()
                .contains("+new file")
        );
    }

    #[test]
    fn partial_mutations_use_selected_diff_options() {
        let temp = TempRepository::new();
        temp.git(["init", "-q"]);
        temp.configure_identity();
        let original = (1..=15)
            .map(|line| format!("line {line}\n"))
            .collect::<String>();
        fs::write(temp.path.join("tracked.txt"), &original).unwrap();
        temp.git(["add", "tracked.txt"]);
        temp.git(["commit", "-qm", "initial"]);

        let repository = Repository::open(&temp.path).unwrap();
        let changed = original
            .replace("line 1\n", "first change\n")
            .replace("line 8\n", "line    8\n")
            .replace("line 15\n", "last change\n");
        fs::write(temp.path.join("tracked.txt"), &changed).unwrap();

        let zero_context = DiffOptions {
            context_lines: 0,
            whole_file: false,
            ignore_whitespace: false,
        };
        let zero_context_diff = repository
            .diff_with_options("tracked.txt", false, zero_context)
            .unwrap();
        assert_eq!(
            zero_context_diff
                .lines()
                .filter(|line| line.starts_with("@@ "))
                .count(),
            3
        );
        repository
            .apply_diff_hunk_with_options("tracked.txt", 0, false, zero_context)
            .unwrap();
        let staged = repository.diff("tracked.txt", true).unwrap();
        assert!(staged.contains("+first change"));
        assert!(!staged.contains("+last change"));
        repository
            .apply_diff_hunk_with_options("tracked.txt", 0, true, zero_context)
            .unwrap();
        assert!(repository.diff("tracked.txt", true).unwrap().is_empty());

        let ignore_whitespace = DiffOptions {
            context_lines: 0,
            whole_file: false,
            ignore_whitespace: true,
        };
        repository
            .apply_diff_line_with_options(
                "tracked.txt",
                1,
                "+first change",
                false,
                ignore_whitespace,
            )
            .unwrap();
        let staged = repository.diff("tracked.txt", true).unwrap();
        assert!(staged.contains("+first change"));
        assert!(!staged.contains("+line    8"));
        repository
            .apply_diff_line_with_options(
                "tracked.txt",
                0,
                "+first change",
                true,
                ignore_whitespace,
            )
            .unwrap();
        assert!(repository.diff("tracked.txt", true).unwrap().is_empty());

        repository
            .revert_diff_line_with_options("tracked.txt", 3, "+last change", ignore_whitespace)
            .unwrap();
        let final_contents = fs::read_to_string(temp.path.join("tracked.txt"))
            .unwrap()
            .replace("\r\n", "\n");
        assert_eq!(
            final_contents,
            original
                .replace("line 1\n", "first change\n")
                .replace("line 8\n", "line    8\n")
                .replace("line 15\n", "")
        );
        assert!(repository.diff("tracked.txt", true).unwrap().is_empty());
    }

    #[test]
    fn fetch_pruning_follows_effective_repository_configuration() {
        let temp = TempRepository::new();
        temp.git(["init", "-q"]);
        let repository = Repository::open(&temp.path).unwrap();
        assert!(!repository.prune_during_fetch().unwrap());
        temp.git(["config", "gui.pruneduringfetch", "true"]);
        assert!(repository.prune_during_fetch().unwrap());
        temp.git(["config", "gui.pruneduringfetch", "false"]);
        assert!(!repository.prune_during_fetch().unwrap());
    }

    #[test]
    fn detached_commit_warning_respects_config_and_rebase_state() {
        let temp = TempRepository::new();
        temp.git(["init", "-q"]);
        temp.git(["config", "user.name", "Rust Git GUI Test"]);
        temp.git(["config", "user.email", "rust-git-gui@example.invalid"]);
        fs::write(temp.path.join("tracked.txt"), "initial\n").unwrap();
        temp.git(["add", "tracked.txt"]);
        temp.git(["commit", "-qm", "initial"]);

        let repository = Repository::open(&temp.path).unwrap();
        assert!(!repository.warn_before_detached_commit().unwrap());

        temp.git(["checkout", "--detach", "-q", "HEAD"]);
        assert!(repository.warn_before_detached_commit().unwrap());
        temp.git(["config", "gui.warndetachedcommit", "false"]);
        assert!(!repository.warn_before_detached_commit().unwrap());
        temp.git(["config", "gui.warndetachedcommit", "true"]);
        assert!(repository.warn_before_detached_commit().unwrap());

        fs::create_dir_all(repository.git_dir.join("rebase-merge")).unwrap();
        fs::write(
            repository.git_dir.join("rebase-merge/head-name"),
            "refs/heads/main\n",
        )
        .unwrap();
        assert!(!repository.warn_before_detached_commit().unwrap());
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
    fn stage_tracked_does_not_add_untracked_files() {
        let temp = TempRepository::new();
        temp.git(["init", "-q"]);
        temp.git(["config", "user.name", "Rust Git GUI Test"]);
        temp.git(["config", "user.email", "rust-git-gui@example.invalid"]);
        fs::write(temp.path.join("tracked.txt"), "before\n").unwrap();
        temp.git(["add", "tracked.txt"]);
        temp.git(["commit", "-qm", "initial"]);
        fs::write(temp.path.join("tracked.txt"), "after\n").unwrap();
        fs::write(temp.path.join("untracked.txt"), "new\n").unwrap();

        let repository = Repository::open(&temp.path).unwrap();
        repository.stage_tracked().unwrap();
        let statuses = repository.status().unwrap();
        let tracked = statuses
            .iter()
            .find(|status| status.path == Path::new("tracked.txt"))
            .unwrap();
        let untracked = statuses
            .iter()
            .find(|status| status.path == Path::new("untracked.txt"))
            .unwrap();
        assert!(tracked.is_staged());
        assert_eq!(untracked.index_status, '?');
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
        let untracked_path = "untracked file.txt";
        fs::write(temp.path.join(untracked_path), "new file\nsecond line\n").unwrap();
        repository
            .revert_diff_line(untracked_path, 0, "+new file")
            .unwrap();
        assert_eq!(
            fs::read_to_string(temp.path.join(untracked_path))
                .unwrap()
                .replace("\r\n", "\n"),
            "second line\n"
        );
        let untracked = repository
            .status()
            .unwrap()
            .into_iter()
            .find(|status| status.path == Path::new(untracked_path))
            .unwrap();
        assert_eq!(
            untracked.index_status, '?',
            "reverting an untracked line must not add it to the index"
        );
        assert!(temp.path.join(untracked_path).exists());
    }

    #[test]
    fn revert_hunk_preserves_other_hunks_and_index_and_rejects_stale_previews() {
        let temp = TempRepository::new();
        temp.git(["init", "-q"]);
        temp.configure_identity();
        temp.git(["config", "core.autocrlf", "false"]);
        let original = (1..=30)
            .map(|line| format!("line {line}\n"))
            .collect::<String>();
        fs::write(temp.path.join("tracked.txt"), &original).unwrap();
        temp.git(["add", "tracked.txt"]);
        temp.git(["commit", "-qm", "base"]);
        let staged = original.replace("line 1\n", "staged first line\n");
        fs::write(temp.path.join("tracked.txt"), &staged).unwrap();
        temp.git(["add", "tracked.txt"]);
        let changed = staged
            .replace("line 5\n", "working five\n")
            .replace("line 25\n", "working twenty-five\n");
        fs::write(temp.path.join("tracked.txt"), &changed).unwrap();
        let repository = Repository::open(&temp.path).unwrap();
        let index = repository
            .git_output(["ls-files", "--stage", "-z"])
            .unwrap()
            .stdout;
        let options = DiffOptions {
            context_lines: 1,
            whole_file: false,
            ignore_whitespace: false,
        };
        let diff = repository
            .diff_with_options("tracked.txt", false, options)
            .unwrap();
        let patch = diff_hunk_patch(&diff, 0).unwrap();
        let undo = repository
            .revert_diff_hunk_with_undo("tracked.txt", 0, &patch, options)
            .unwrap();
        assert_eq!(
            fs::read_to_string(temp.path.join("tracked.txt")).unwrap(),
            staged.replace("line 25\n", "working twenty-five\n")
        );
        repository.undo_revert(&undo).unwrap();
        assert_eq!(
            fs::read_to_string(temp.path.join("tracked.txt")).unwrap(),
            changed
        );
        let stale_patch = diff_hunk_patch(&diff, 1).unwrap();
        let later_edit = changed.replace("working twenty-five", "later edit");
        fs::write(temp.path.join("tracked.txt"), &later_edit).unwrap();
        let error = repository
            .revert_diff_hunk_with_undo("tracked.txt", 1, &stale_patch, options)
            .unwrap_err();
        assert!(error.to_string().contains("selected hunk changed"));
        assert_eq!(
            fs::read_to_string(temp.path.join("tracked.txt")).unwrap(),
            later_edit
        );
        assert_eq!(
            repository
                .git_output(["ls-files", "--stage", "-z"])
                .unwrap()
                .stdout,
            index
        );
    }

    #[test]
    fn revert_hunk_undo_handles_untracked_no_newline_deleted_files_and_ignored_whitespace() {
        let temp = TempRepository::new();
        temp.git(["init", "-q"]);
        temp.configure_identity();
        temp.git(["config", "core.autocrlf", "false"]);
        fs::write(temp.path.join("tracked.txt"), "a b\nstable\noriginal\n").unwrap();
        temp.git(["add", "tracked.txt"]);
        temp.git(["commit", "-qm", "base"]);
        let repository = Repository::open(&temp.path).unwrap();
        let index = repository
            .git_output(["ls-files", "--stage", "-z"])
            .unwrap()
            .stdout;
        for context_lines in [0, 3] {
            let options = DiffOptions {
                context_lines,
                whole_file: false,
                ignore_whitespace: true,
            };
            fs::write(temp.path.join("tracked.txt"), "a  b\nstable\nchanged\n").unwrap();
            let diff = repository
                .diff_with_options("tracked.txt", false, options)
                .unwrap();
            let undo = repository
                .revert_diff_hunk_with_undo(
                    "tracked.txt",
                    0,
                    &diff_hunk_patch(&diff, 0).unwrap(),
                    options,
                )
                .unwrap();
            assert_eq!(
                fs::read_to_string(temp.path.join("tracked.txt")).unwrap(),
                "a  b\nstable\noriginal\n"
            );
            repository.undo_revert(&undo).unwrap();
            assert_eq!(
                fs::read_to_string(temp.path.join("tracked.txt")).unwrap(),
                "a  b\nstable\nchanged\n"
            );
        }

        fs::remove_file(temp.path.join("tracked.txt")).unwrap();
        let diff = repository.diff("tracked.txt", false).unwrap();
        let undo = repository
            .revert_diff_hunk_with_undo(
                "tracked.txt",
                0,
                &diff_hunk_patch(&diff, 0).unwrap(),
                DiffOptions::default(),
            )
            .unwrap();
        assert_eq!(
            fs::read_to_string(temp.path.join("tracked.txt")).unwrap(),
            "a b\nstable\noriginal\n"
        );
        repository.undo_revert(&undo).unwrap();
        assert!(!temp.path.join("tracked.txt").exists());

        let path = "untracked [file].txt";
        fs::write(temp.path.join(path), "first\nlast without newline").unwrap();
        let diff = repository.untracked_diff(path).unwrap();
        let undo = repository
            .revert_diff_hunk_with_undo(
                path,
                0,
                &diff_hunk_patch(&diff, 0).unwrap(),
                DiffOptions::default(),
            )
            .unwrap();
        assert_eq!(fs::read(temp.path.join(path)).unwrap(), b"");
        repository.undo_revert(&undo).unwrap();
        assert_eq!(
            fs::read(temp.path.join(path)).unwrap(),
            b"first\nlast without newline"
        );
        assert_eq!(
            repository
                .git_output(["ls-files", "--stage", "-z"])
                .unwrap()
                .stdout,
            index
        );

        let untracked_path = "new file.txt";
        let untracked = "first\nsecond\nthird without newline";
        fs::write(temp.path.join(untracked_path), untracked).unwrap();
        let untracked_undo = repository
            .revert_diff_lines_with_undo(
                untracked_path,
                &[
                    (0, "+first".to_owned()),
                    (1, "+second".to_owned()),
                    (2, "+third without newline".to_owned()),
                ],
                DiffOptions::default(),
            )
            .unwrap();
        assert_eq!(fs::read(temp.path.join(untracked_path)).unwrap(), b"");
        repository.undo_revert(&untracked_undo).unwrap();
        assert_eq!(
            fs::read(temp.path.join(untracked_path)).unwrap(),
            untracked.as_bytes()
        );
    }

    #[test]
    fn undo_revert_restores_tracked_and_untracked_edits_without_changing_index() {
        let temp = TempRepository::new();
        temp.git(["init", "-q"]);
        temp.configure_identity();
        temp.git(["config", "core.autocrlf", "false"]);
        fs::write(temp.path.join("tracked.txt"), "one\nbase\nthree\n").unwrap();
        temp.git(["add", "tracked.txt"]);
        temp.git(["commit", "-qm", "base"]);
        fs::write(temp.path.join("tracked.txt"), "one\nstaged\nthree\n").unwrap();
        temp.git(["add", "tracked.txt"]);
        let repository = Repository::open(&temp.path).unwrap();
        let index = repository
            .git_output(["ls-files", "--stage", "-z"])
            .unwrap()
            .stdout;
        for (contents, change_index, line) in [
            ("one\nworking\nthree\n", 1, "+working"),
            ("one\nthree\n", 0, "-staged"),
            (
                "one\nstaged\nthree\nlast without newline",
                0,
                "+last without newline",
            ),
        ] {
            fs::write(temp.path.join("tracked.txt"), contents).unwrap();
            let undo = repository
                .revert_diff_line_with_undo(
                    "tracked.txt",
                    change_index,
                    line,
                    DiffOptions::default(),
                )
                .unwrap();
            assert_ne!(
                fs::read(temp.path.join("tracked.txt")).unwrap(),
                contents.as_bytes()
            );
            repository.undo_revert(&undo).unwrap();
            assert_eq!(
                fs::read(temp.path.join("tracked.txt")).unwrap(),
                contents.as_bytes()
            );
            assert_eq!(
                repository
                    .git_output(["ls-files", "--stage", "-z"])
                    .unwrap()
                    .stdout,
                index
            );
        }
        for contents in ["new line\nsecond line\n", "single without newline"] {
            let path = "untracked [one].txt";
            fs::write(temp.path.join(path), contents).unwrap();
            let line = format!("+{}", contents.lines().next().unwrap());
            let undo = repository
                .revert_diff_line_with_undo(path, 0, &line, DiffOptions::default())
                .unwrap();
            repository.undo_revert(&undo).unwrap();
            assert_eq!(fs::read(temp.path.join(path)).unwrap(), contents.as_bytes());
            assert_eq!(
                repository
                    .git_output(["ls-files", "--stage", "-z"])
                    .unwrap()
                    .stdout,
                index
            );
        }
        fs::write(temp.path.join("without newline.txt"), "payload").unwrap();
        repository
            .apply_diff_line("without newline.txt", 0, "+payload", false)
            .unwrap();
        repository
            .apply_diff_line("without newline.txt", 0, "+payload", true)
            .unwrap();
        assert_eq!(
            fs::read(temp.path.join("without newline.txt")).unwrap(),
            b"payload"
        );
        assert_eq!(
            repository
                .git_output(["ls-files", "--stage", "-z"])
                .unwrap()
                .stdout,
            index
        );
    }

    #[test]
    fn undo_revert_refuses_later_edits_and_another_repository_without_consuming_the_token() {
        let temp = TempRepository::new();
        temp.git(["init", "-q"]);
        temp.configure_identity();
        temp.git(["config", "core.autocrlf", "false"]);
        fs::write(temp.path.join("tracked.txt"), "base\n").unwrap();
        temp.git(["add", "tracked.txt"]);
        temp.git(["commit", "-qm", "base"]);
        fs::write(temp.path.join("tracked.txt"), "base\nlocal edit\n").unwrap();
        let repository = Repository::open(&temp.path).unwrap();
        let undo = repository
            .revert_diff_line_with_undo("tracked.txt", 0, "+local edit", DiffOptions::default())
            .unwrap();
        let other = TempRepository::new();
        other.git(["init", "-q"]);
        fs::write(other.path.join("tracked.txt"), "base\n").unwrap();
        assert!(
            Repository::open(&other.path)
                .unwrap()
                .undo_revert(&undo)
                .unwrap_err()
                .to_string()
                .contains("another repository")
        );
        assert_eq!(
            fs::read_to_string(other.path.join("tracked.txt")).unwrap(),
            "base\n"
        );
        fs::write(temp.path.join("tracked.txt"), "later edit\n").unwrap();
        assert!(
            repository
                .undo_revert(&undo)
                .unwrap_err()
                .to_string()
                .contains("file changed since")
        );
        assert_eq!(
            fs::read_to_string(temp.path.join("tracked.txt")).unwrap(),
            "later edit\n"
        );
        fs::write(temp.path.join("tracked.txt"), "base\n").unwrap();
        repository.undo_revert(&undo).unwrap();
        assert_eq!(
            fs::read_to_string(temp.path.join("tracked.txt")).unwrap(),
            "base\nlocal edit\n"
        );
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
    fn stages_and_unstages_single_line_in_untracked_file() {
        let temp = TempRepository::new();
        temp.git(["init", "-q"]);
        let path = "new file.txt";
        let contents = "first line\nsecond line\nthird line\n";
        fs::write(temp.path.join(path), contents).unwrap();
        let repository = Repository::open(&temp.path).unwrap();

        repository
            .apply_diff_line(path, 1, "+second line", false)
            .unwrap();
        repository
            .apply_diff_line(path, 1, "+third line", false)
            .unwrap();
        let staged = repository.diff(path, true).unwrap();
        assert!(staged.contains("+second line"));
        assert!(staged.contains("+third line"));
        assert!(!staged.contains("+first line"));
        assert_eq!(fs::read_to_string(temp.path.join(path)).unwrap(), contents);

        repository
            .apply_diff_line(path, 0, "+second line", true)
            .unwrap();
        let staged = repository.diff(path, true).unwrap();
        assert!(staged.contains("+third line"));
        assert!(!staged.contains("+second line"));
        assert_eq!(fs::read_to_string(temp.path.join(path)).unwrap(), contents);

        repository
            .apply_diff_line(path, 0, "+third line", true)
            .unwrap();
        assert!(repository.diff(path, true).unwrap().is_empty());
        let untracked = repository
            .status()
            .unwrap()
            .into_iter()
            .find(|status| status.path == Path::new(path))
            .unwrap();
        assert_eq!(untracked.index_status, '?');
        assert_eq!(fs::read_to_string(temp.path.join(path)).unwrap(), contents);

        assert!(
            repository
                .apply_diff_line(path, 0, "+stale line", false)
                .is_err()
        );
        assert_eq!(fs::read_to_string(temp.path.join(path)).unwrap(), contents);
    }

    #[test]
    fn reverts_and_undoes_selected_lines_as_one_transaction() {
        let temp = TempRepository::new();
        temp.git(["init", "-q"]);
        temp.configure_identity();
        temp.git(["config", "core.autocrlf", "false"]);
        fs::write(temp.path.join("file.txt"), "one\nold a\nold b\nfour\n").unwrap();
        temp.git(["add", "file.txt"]);
        temp.git(["commit", "-qm", "base"]);
        let changed = "one\nnew a\nnew b\nfour\n";
        fs::write(temp.path.join("file.txt"), changed).unwrap();
        let repository = Repository::open(&temp.path).unwrap();
        let index = repository
            .git_output(["ls-files", "--stage", "-z"])
            .unwrap()
            .stdout;
        let lines = [
            (0, "-old a".to_owned()),
            (1, "-old b".to_owned()),
            (2, "+new a".to_owned()),
            (3, "+new b".to_owned()),
        ];

        let undo = repository
            .revert_diff_lines_with_undo("file.txt", &lines, DiffOptions::default())
            .unwrap();
        assert_eq!(
            fs::read_to_string(temp.path.join("file.txt")).unwrap(),
            "one\nold a\nold b\nfour\n"
        );
        assert_eq!(
            repository
                .git_output(["ls-files", "--stage", "-z"])
                .unwrap()
                .stdout,
            index
        );

        repository.undo_revert(&undo).unwrap();
        assert_eq!(
            fs::read_to_string(temp.path.join("file.txt")).unwrap(),
            changed
        );
        assert_eq!(
            repository
                .git_output(["ls-files", "--stage", "-z"])
                .unwrap()
                .stdout,
            index
        );
    }

    #[test]
    fn multi_line_index_operations_prevalidate_every_selection() {
        let temp = TempRepository::new();
        temp.git(["init", "-q"]);
        temp.configure_identity();
        temp.git(["config", "core.autocrlf", "false"]);
        fs::write(temp.path.join("file.txt"), "one\ntwo\nthree\n").unwrap();
        temp.git(["add", "file.txt"]);
        temp.git(["commit", "-qm", "base"]);
        fs::write(temp.path.join("file.txt"), "one\nchanged\nthree\nextra\n").unwrap();
        let changed = fs::read(temp.path.join("file.txt")).unwrap();
        let repository = Repository::open(&temp.path).unwrap();

        let error = repository
            .revert_diff_lines_with_undo(
                "file.txt",
                &[(0, "-stale".to_owned()), (2, "+extra".to_owned())],
                DiffOptions::default(),
            )
            .unwrap_err();

        assert!(error.to_string().contains("selected line changed"));
        assert_eq!(fs::read(temp.path.join("file.txt")).unwrap(), changed);

        let index = repository
            .git_output(["ls-files", "--stage", "-z"])
            .unwrap()
            .stdout;
        let stage_error = repository
            .apply_diff_lines_with_options(
                "file.txt",
                &[(0, "-stale".to_owned()), (2, "+extra".to_owned())],
                false,
                DiffOptions::default(),
            )
            .unwrap_err();
        assert!(stage_error.to_string().contains("selected line changed"));
        assert_eq!(
            repository
                .git_output(["ls-files", "--stage", "-z"])
                .unwrap()
                .stdout,
            index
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
            let output = background_command("git")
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
            let output = background_command("git")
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
    fn repository_utilities_rename_verify_and_delete_remote_branch() {
        let temp = TempRepository::new();
        temp.git(["init", "-q", "-b", "main"]);
        temp.git(["config", "user.name", "Rust Git GUI Test"]);
        temp.git(["config", "user.email", "rust-gui@example.invalid"]);
        fs::write(temp.path.join("file.txt"), "one\n").unwrap();
        temp.git(["add", "file.txt"]);
        temp.git(["commit", "-qm", "initial"]);
        let repository = Repository::open(&temp.path).unwrap();

        repository.rename_branch("main", "primary").unwrap();
        assert!(
            repository
                .branches()
                .unwrap()
                .contains(&"primary".to_owned())
        );
        assert!(
            repository
                .verify_database()
                .unwrap()
                .contains("successfully")
                || repository.verify_database().unwrap().trim().is_empty()
        );
        assert!(repository.count_objects().unwrap().contains("count:"));
        fs::write(temp.path.join("file.txt"), "discard me\n").unwrap();
        repository.reset_hard().unwrap();
        assert_eq!(
            fs::read_to_string(temp.path.join("file.txt")).unwrap(),
            "one\n"
        );

        let remote = temp.path.join("remote.git");
        let clone = background_command("git")
            .args(["clone", "--bare", "."])
            .arg(&remote)
            .current_dir(&temp.path)
            .output()
            .unwrap();
        assert!(clone.status.success());
        temp.git(["remote", "add", "origin", remote.to_str().unwrap()]);
        temp.git(["push", "origin", "primary:refs/heads/obsolete"]);
        temp.git(["fetch", "origin"]);
        repository
            .delete_remote_branches(
                "origin",
                &["refs/remotes/origin/obsolete".to_owned()],
                &CancellationToken::default(),
            )
            .unwrap();
        let refs = background_command("git")
            .args(["for-each-ref", "--format=%(refname)", "refs/heads"])
            .current_dir(&remote)
            .output()
            .unwrap();
        assert!(
            !String::from_utf8_lossy(&refs.stdout)
                .lines()
                .any(|branch| branch == "refs/heads/obsolete")
        );
    }

    #[test]
    fn working_copy_file_rejects_missing_and_escaping_paths() {
        let temp = TempRepository::new();
        temp.git(["init"]);
        let repository = Repository::open(&temp.path).unwrap();
        fs::write(temp.path.join("existing.txt"), "content\n").unwrap();

        assert_eq!(
            repository
                .working_copy_file(Path::new("existing.txt"))
                .unwrap(),
            temp.path.join("existing.txt").canonicalize().unwrap()
        );
        let missing = repository
            .working_copy_file(Path::new("deleted.txt"))
            .unwrap_err();
        assert_eq!(missing.kind(), io::ErrorKind::NotFound);
        assert!(
            missing
                .to_string()
                .contains("cannot open missing working-tree file: deleted.txt")
        );
        for path in [Path::new("../outside.txt"), Path::new(r"C:\outside.txt")] {
            let error = repository.working_copy_file(path).unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
            assert!(error.to_string().contains("escapes the working copy"));
        }
    }

    #[test]
    fn remote_branch_deletion_enforces_merged_into_before_pushing() {
        let temp = TempRepository::new();
        temp.git(["init", "-q", "-b", "main"]);
        temp.configure_identity();
        fs::write(temp.path.join("file.txt"), "base\n").unwrap();
        temp.git(["add", "file.txt"]);
        temp.git(["commit", "-qm", "base"]);
        let remote = temp.path.join("remote.git");
        let clone = background_command("git")
            .args(["init", "--bare", "-q"])
            .arg(&remote)
            .output()
            .unwrap();
        assert!(clone.status.success());
        temp.git(["remote", "add", "origin", remote.to_str().unwrap()]);
        temp.git(["push", "-u", "origin", "main"]);
        temp.git(["branch", "merged"]);
        temp.git(["push", "origin", "merged"]);
        temp.git(["checkout", "-qb", "unmerged"]);
        fs::write(temp.path.join("file.txt"), "base\nunmerged\n").unwrap();
        temp.git(["add", "file.txt"]);
        temp.git(["commit", "-qm", "unmerged"]);
        temp.git(["push", "origin", "unmerged"]);
        temp.git(["checkout", "-q", "main"]);
        temp.git(["fetch", "origin"]);
        let repository = Repository::open(&temp.path).unwrap();

        let selected = [
            "refs/remotes/origin/merged".to_owned(),
            "refs/remotes/origin/unmerged".to_owned(),
        ];
        let error = repository
            .delete_remote_branches_with_policy(
                "origin",
                &selected,
                Some("main"),
                &CancellationToken::default(),
            )
            .unwrap_err();
        assert!(error.to_string().contains("unmerged"));
        assert!(error.to_string().contains("not merged into 'main'"));

        let refs = || {
            let output = background_command("git")
                .args(["for-each-ref", "--format=%(refname)", "refs/heads"])
                .current_dir(&remote)
                .output()
                .unwrap();
            String::from_utf8_lossy(&output.stdout).to_string()
        };
        assert!(refs().contains("refs/heads/merged"));
        assert!(refs().contains("refs/heads/unmerged"));

        repository
            .delete_remote_branches_with_policy(
                "origin",
                &["refs/remotes/origin/merged".to_owned()],
                Some("main"),
                &CancellationToken::default(),
            )
            .unwrap();
        assert!(!refs().contains("refs/heads/merged"));
        assert!(refs().contains("refs/heads/unmerged"));

        repository
            .delete_remote_branches(
                "origin",
                &["refs/remotes/origin/unmerged".to_owned()],
                &CancellationToken::default(),
            )
            .unwrap();
        assert!(!refs().contains("refs/heads/unmerged"));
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
        repository
            .apply_diff_hunk("untracked.txt", 0, false)
            .unwrap();
        assert!(
            repository
                .diff("untracked.txt", true)
                .unwrap()
                .contains("+new file")
        );
        repository
            .apply_diff_hunk("untracked.txt", 0, true)
            .unwrap();
        assert!(repository.diff("untracked.txt", true).unwrap().is_empty());
        let untracked = repository
            .status()
            .unwrap()
            .into_iter()
            .find(|status| status.path == Path::new("untracked.txt"))
            .unwrap();
        assert_eq!(untracked.index_status, '?');
        assert!(temp.path.join("untracked.txt").exists());
    }

    #[test]
    fn hunk_staging_rejects_a_changed_preview_without_mutating_the_index() {
        let temp = TempRepository::new();
        temp.git(["init", "-q"]);
        temp.configure_identity();
        fs::write(temp.path.join("tracked.txt"), "base\nmiddle\nend\n").unwrap();
        temp.git(["add", "tracked.txt"]);
        temp.git(["commit", "-qm", "base"]);
        fs::write(temp.path.join("tracked.txt"), "changed\nmiddle\nend\n").unwrap();

        let repository = Repository::open(&temp.path).unwrap();
        let stale_patch =
            diff_hunk_patch(&repository.diff("tracked.txt", false).unwrap(), 0).unwrap();
        fs::write(temp.path.join("tracked.txt"), "newer\nmiddle\nend\n").unwrap();
        let before = repository
            .git_output(["show", ":tracked.txt"])
            .unwrap()
            .stdout;

        let error = repository
            .apply_diff_hunk_patch_with_options(
                "tracked.txt",
                0,
                false,
                DiffOptions::default(),
                &stale_patch,
            )
            .unwrap_err();

        assert!(error.to_string().contains("selected hunk changed"));
        assert_eq!(
            repository
                .git_output(["show", ":tracked.txt"])
                .unwrap()
                .stdout,
            before
        );
    }

    #[test]
    fn file_path_operations_treat_pathspec_metacharacters_literally() {
        let temp = TempRepository::new();
        temp.git(["init", "-q"]);
        temp.configure_identity();
        for (path, contents) in [
            ("[ab].txt", "literal base\n"),
            ("a.txt", "a base\n"),
            ("b.txt", "b base\n"),
        ] {
            fs::write(temp.path.join(path), contents).unwrap();
        }
        temp.git(["add", "-A"]);
        temp.git(["commit", "-qm", "initial"]);

        let repository = Repository::open(&temp.path).unwrap();
        for (path, contents) in [
            ("[ab].txt", "literal changed\n"),
            ("a.txt", "a changed\n"),
            ("b.txt", "b changed\n"),
        ] {
            fs::write(temp.path.join(path), contents).unwrap();
        }

        let diff = repository.diff("[ab].txt", false).unwrap();
        assert!(diff.contains("+literal changed"));
        assert!(!diff.contains("a changed"));
        assert!(!diff.contains("b changed"));

        repository.stage("[ab].txt").unwrap();
        let statuses = repository.status().unwrap();
        for status in statuses {
            if status.path == Path::new("[ab].txt") {
                assert!(status.is_staged());
            } else {
                assert!(
                    !status.is_staged(),
                    "unexpectedly staged {}",
                    status.path.display()
                );
            }
        }

        repository.unstage("[ab].txt").unwrap();
        repository.discard_worktree("[ab].txt").unwrap();
        assert_eq!(
            fs::read_to_string(temp.path.join("[ab].txt"))
                .unwrap()
                .replace("\r\n", "\n"),
            "literal base\n"
        );
        assert_eq!(
            fs::read_to_string(temp.path.join("a.txt"))
                .unwrap()
                .replace("\r\n", "\n"),
            "a changed\n"
        );
        assert_eq!(
            fs::read_to_string(temp.path.join("b.txt"))
                .unwrap()
                .replace("\r\n", "\n"),
            "b changed\n"
        );
    }

    #[test]
    fn unstaging_a_renamed_path_unstages_both_paths_and_preserves_worktree_rename() {
        let temp = TempRepository::new();
        temp.git(["init", "-q"]);
        temp.configure_identity();
        fs::write(temp.path.join("old name.txt"), "contents\n").unwrap();
        temp.git(["add", "old name.txt"]);
        temp.git(["commit", "-qm", "initial"]);

        fs::rename(
            temp.path.join("old name.txt"),
            temp.path.join("new name.txt"),
        )
        .unwrap();
        temp.git(["add", "-A"]);
        let repository = Repository::open(&temp.path).unwrap();
        assert!(
            repository.status().unwrap().iter().any(|status| status.path
                == Path::new("new name.txt")
                && status.index_status == 'R')
        );

        repository.unstage("new name.txt").unwrap();

        let statuses = repository.status().unwrap();
        let old_path = statuses
            .iter()
            .find(|status| status.path == Path::new("old name.txt"))
            .unwrap();
        let new_path = statuses
            .iter()
            .find(|status| status.path == Path::new("new name.txt"))
            .unwrap();
        assert!(!old_path.is_staged());
        assert_eq!(old_path.worktree_status, 'D');
        assert_eq!(new_path.index_status, '?');
        assert!(temp.path.join("new name.txt").is_file());
        assert!(!temp.path.join("old name.txt").exists());
        assert!(repository.diff("old name.txt", true).unwrap().is_empty());
        assert!(repository.diff("new name.txt", true).unwrap().is_empty());

        temp.git(["add", "-A"]);
        repository.unstage("old name.txt").unwrap();
        let statuses = repository.status().unwrap();
        assert!(statuses.iter().any(
            |status| status.path == Path::new("old name.txt") && status.worktree_status == 'D'
        ));
        assert!(
            statuses.iter().any(
                |status| status.path == Path::new("new name.txt") && status.index_status == '?'
            )
        );
        assert!(repository.diff("old name.txt", true).unwrap().is_empty());
        assert!(repository.diff("new name.txt", true).unwrap().is_empty());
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
    fn prepared_commit_messages_resolve_template_paths_and_worktree_local_squash_messages() {
        let temp = TempRepository::new();
        temp.git(["init", "-q"]);
        temp.configure_identity();
        temp.git(["commit", "--allow-empty", "-qm", "initial"]);
        let template = temp.path.join("template with spaces.txt");
        fs::write(
            &template,
            "\r\n  subject  \r\n\r\n# literal instructions \t\r\n",
        )
        .unwrap();
        temp.git(["config", "commit.template", "template with spaces.txt"]);
        let repository = Repository::open(&temp.path).unwrap();
        assert_eq!(
            repository.prepared_commit_message().unwrap().as_deref(),
            Some("subject\n\n# literal instructions")
        );
        temp.git(["config", "commit.template", template.to_str().unwrap()]);
        assert_eq!(
            repository.prepared_commit_message().unwrap().as_deref(),
            Some("subject\n\n# literal instructions")
        );
        let worktree = temp.path.join("linked worktree");
        temp.git([
            "worktree",
            "add",
            "-q",
            "-b",
            "linked",
            worktree.to_str().unwrap(),
        ]);
        fs::write(repository.git_dir.join("SQUASH_MSG"), "main squash\n").unwrap();
        let linked = Repository::open(&worktree).unwrap();
        assert_eq!(
            linked.prepared_commit_message().unwrap().as_deref(),
            Some("subject\n\n# literal instructions")
        );
        fs::write(linked.git_dir.join("SQUASH_MSG"), "linked squash\n").unwrap();
        assert_eq!(
            linked.prepared_commit_message().unwrap().as_deref(),
            Some("linked squash")
        );
        assert_eq!(
            repository.prepared_commit_message().unwrap().as_deref(),
            Some("main squash")
        );

        temp.git(["config", "commit.template", "missing template.txt"]);
        assert_eq!(
            repository.prepared_commit_message().unwrap().as_deref(),
            Some("main squash")
        );
        fs::remove_file(repository.git_dir.join("SQUASH_MSG")).unwrap();
        let error = repository.prepared_commit_message().unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::NotFound);
        assert!(error.to_string().contains("missing template.txt"));
        fs::write(temp.path.join("missing template.txt"), [0xff]).unwrap();
        assert_eq!(
            repository.prepared_commit_message().unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
        temp.git(["config", "commit.template", ""]);
        assert!(repository.prepared_commit_message().unwrap().is_none());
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
            .commit(
                "amended subject  \r\n\r\n# literal comment  \r\n\r\n\r\nbody with trailing space \r\n\n",
                true,
            )
            .unwrap();

        let count = background_command("git")
            .args(["rev-list", "--count", "HEAD"])
            .current_dir(&temp.path)
            .output()
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&count.stdout).trim(), "2");

        let subject = background_command("git")
            .args(["log", "-1", "--format=%s"])
            .current_dir(&temp.path)
            .output()
            .unwrap();
        assert_eq!(
            String::from_utf8_lossy(&subject.stdout).trim(),
            "amended subject"
        );
        let amended_object = background_command("git")
            .args(["cat-file", "commit", "HEAD"])
            .current_dir(&temp.path)
            .output()
            .unwrap();
        let amended_object = String::from_utf8_lossy(&amended_object.stdout);
        let amended_message = amended_object.split_once("\n\n").unwrap().1;
        assert_eq!(
            amended_message,
            "amended subject\n\n# literal comment\n\nbody with trailing space\n"
        );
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
    fn amend_snapshot_lists_the_previous_commit_files_as_staged() {
        let temp = TempRepository::new();
        temp.git(["init", "-q"]);
        temp.configure_identity();
        fs::write(temp.path.join("base.txt"), "base\n").unwrap();
        temp.git(["add", "base.txt"]);
        temp.git(["commit", "-qm", "base"]);
        fs::write(temp.path.join("base.txt"), "changed\n").unwrap();
        fs::write(temp.path.join("new.txt"), "new\n").unwrap();
        temp.git(["add", "base.txt", "new.txt"]);
        temp.git(["commit", "-qm", "commit being amended"]);

        let repository = Repository::open(&temp.path).unwrap();
        let normal = repository.snapshot_for_gui().unwrap();
        assert!(normal.statuses.is_empty());
        let amend = repository.amend_snapshot_for_gui().unwrap();
        assert_eq!(
            amend
                .statuses
                .iter()
                .map(|status| (
                    status.path.clone(),
                    status.index_status,
                    status.worktree_status
                ))
                .collect::<Vec<_>>(),
            [
                (PathBuf::from("base.txt"), 'M', ' '),
                (PathBuf::from("new.txt"), 'A', ' '),
            ]
        );
        assert!(
            repository
                .amend_diff_with_encoding(Path::new("base.txt"), DiffOptions::default(), None,)
                .unwrap()
                .contains("-base")
        );
        let metadata = repository.last_commit_metadata().unwrap().unwrap();
        assert_eq!(
            metadata.author,
            "Rust Git GUI Test <rust-git-gui@example.invalid>"
        );
        assert_eq!(metadata.parent_count, 1);
        let timezone = metadata.author_date.split_whitespace().last().unwrap();
        assert_eq!(timezone.len(), 5);
        assert!(matches!(timezone.as_bytes()[0], b'+' | b'-'));
        assert!(timezone.as_bytes()[1..].iter().all(u8::is_ascii_digit));
    }

    #[test]
    fn amend_snapshot_supports_the_initial_commit() {
        let temp = TempRepository::new();
        temp.git(["init", "-q"]);
        temp.configure_identity();
        fs::write(temp.path.join("initial.txt"), "first\n").unwrap();
        temp.git(["add", "initial.txt"]);
        temp.git(["commit", "-qm", "initial"]);

        let repository = Repository::open(&temp.path).unwrap();
        let metadata = repository.last_commit_metadata().unwrap().unwrap();
        assert_eq!(metadata.parent_count, 0);
        let amend = repository.amend_snapshot_for_gui().unwrap();
        assert_eq!(
            amend
                .statuses
                .iter()
                .map(|status| (
                    status.path.clone(),
                    status.index_status,
                    status.worktree_status
                ))
                .collect::<Vec<_>>(),
            [(PathBuf::from("initial.txt"), 'A', ' ')]
        );
        let diff = repository
            .amend_diff_with_encoding(Path::new("initial.txt"), DiffOptions::default(), None)
            .unwrap();
        assert!(diff.contains("+first"));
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
        assert!(repository.merge_branch(&current_branch).is_err());
        assert!(repository.status().unwrap().is_empty());
        assert!(!repository.merge_in_progress().unwrap());
    }

    #[test]
    fn merges_a_remote_tracking_branch_and_omits_remote_head_aliases() {
        let temp = TempRepository::new();
        temp.git(["init", "-q"]);
        temp.git(["config", "user.name", "Rust Git GUI Test"]);
        temp.git(["config", "user.email", "rust-git-gui@example.invalid"]);
        fs::write(temp.path.join("tracked.txt"), "base\n").unwrap();
        temp.git(["add", "tracked.txt"]);
        temp.git(["commit", "-qm", "initial"]);

        let repository = Repository::open(&temp.path).unwrap();
        let current_branch = repository.head_label().unwrap();
        temp.git(["switch", "-c", "feature/remote"]);
        fs::write(temp.path.join("remote.txt"), "remote branch\n").unwrap();
        temp.git(["add", "remote.txt"]);
        temp.git(["commit", "-qm", "remote branch change"]);
        temp.git(["update-ref", "refs/remotes/origin/feature/remote", "HEAD"]);
        temp.git([
            "symbolic-ref",
            "refs/remotes/origin/HEAD",
            "refs/remotes/origin/feature/remote",
        ]);
        temp.git(["switch", &current_branch]);

        let remote_branch = "refs/remotes/origin/feature/remote";
        assert_eq!(
            repository.remote_tracking_branches().unwrap(),
            [remote_branch]
        );
        assert!(repository.delete_branch(remote_branch).is_err());
        repository
            .checkout_remote_tracking_branch(remote_branch)
            .unwrap();
        assert_eq!(
            repository.git_output(["rev-parse", "HEAD"]).unwrap().stdout,
            repository
                .git_output(["rev-parse", remote_branch])
                .unwrap()
                .stdout
        );
        assert!(repository.head_label().unwrap().starts_with("HEAD ("));
        temp.git(["switch", &current_branch]);
        assert_eq!(
            repository
                .checkout_remote_tracking_branch_as_local(remote_branch)
                .unwrap(),
            "feature/remote"
        );
        assert_eq!(repository.head_label().unwrap(), "feature/remote");
        assert_eq!(
            repository
                .snapshot_for_gui()
                .unwrap()
                .upstream
                .expect("tracking upstream")
                .name,
            "origin/feature/remote"
        );
        temp.git(["switch", &current_branch]);
        repository
            .checkout_revision_detached("refs/remotes/origin/feature/remote~0")
            .unwrap();
        assert!(repository.head_label().unwrap().starts_with("HEAD ("));
        temp.git(["switch", &current_branch]);
        assert_eq!(
            repository.merge_branch(remote_branch).unwrap(),
            MergeResult::Merged
        );
        assert!(temp.path.join("remote.txt").exists());
        assert!(repository.status().unwrap().is_empty());
    }

    #[test]
    fn creates_matching_branch_from_remote_tracking_ref_and_sets_upstream() {
        let temp = TempRepository::new();
        temp.git(["init", "-q"]);
        temp.configure_identity();
        fs::write(temp.path.join("tracked.txt"), "contents\n").unwrap();
        temp.git(["add", "tracked.txt"]);
        temp.git(["commit", "-qm", "initial"]);
        temp.git(["config", "gui.matchtrackingbranch", "true"]);
        temp.git(["config", "remote.origin.url", "."]);
        temp.git([
            "config",
            "remote.origin.fetch",
            "+refs/heads/*:refs/remotes/origin/*",
        ]);
        let repository = Repository::open(&temp.path).unwrap();
        let commit =
            String::from_utf8(repository.git_output(["rev-parse", "HEAD"]).unwrap().stdout)
                .unwrap();
        temp.git(["update-ref", "refs/remotes/origin/feature", commit.trim()]);

        assert!(repository.match_tracking_branch().unwrap());
        repository
            .create_and_switch_branch_from("feature", Some("refs/remotes/origin/feature"))
            .unwrap();
        assert_eq!(repository.head_label().unwrap(), "feature");
        assert_eq!(
            String::from_utf8_lossy(
                &repository
                    .git_output(["rev-parse", "--abbrev-ref", "@{u}"])
                    .unwrap()
                    .stdout
            )
            .trim(),
            "origin/feature"
        );
    }

    #[test]
    fn branches_and_remote_tracking_are_batched_without_head_aliases() {
        let temp = TempRepository::new();
        temp.git(["init", "-q"]);
        temp.configure_identity();
        temp.git(["commit", "--allow-empty", "-qm", "initial"]);
        temp.git(["branch", "topic"]);
        let commit = String::from_utf8(
            background_command("git")
                .args(["rev-parse", "HEAD"])
                .current_dir(&temp.path)
                .output()
                .unwrap()
                .stdout,
        )
        .unwrap();
        temp.git(["update-ref", "refs/remotes/origin/main", commit.trim()]);
        temp.git([
            "symbolic-ref",
            "refs/remotes/origin/HEAD",
            "refs/remotes/origin/main",
        ]);
        let repository = Repository::open(&temp.path).unwrap();
        let (branches, remote_branches) = repository.branches_and_remote_tracking().unwrap();
        assert!(branches.contains(&"topic".to_owned()));
        assert_eq!(remote_branches, ["refs/remotes/origin/main"]);
    }

    #[test]
    fn gui_rescan_honors_trust_modification_time_setting() {
        let temp = TempRepository::new();
        temp.git(["init", "-q"]);
        temp.configure_identity();
        fs::write(temp.path.join("tracked.txt"), "initial\n").unwrap();
        temp.git(["add", "tracked.txt"]);
        temp.git(["commit", "-qm", "initial"]);
        let repository = Repository::open(&temp.path).unwrap();

        assert!(!repository.trust_modification_time().unwrap());
        assert!(repository.snapshot_for_gui().unwrap().statuses.is_empty());
        fs::write(temp.path.join("tracked.txt"), "changed\n").unwrap();
        let changed = repository.snapshot_for_gui().unwrap();
        assert_eq!(changed.statuses[0].worktree_status, 'M');

        temp.git(["config", "gui.trustmtime", "true"]);
        assert!(repository.trust_modification_time().unwrap());
        repository.snapshot_for_gui().unwrap();
    }

    #[test]
    fn repository_gui_behavior_options_round_trip_and_feed_native_diff_options() {
        let temp = TempRepository::new();
        temp.git(["init", "-q"]);
        let repository = Repository::open(&temp.path).unwrap();
        let defaults = repository.gui_behavior_options().unwrap();
        assert_eq!(defaults.diff_context_lines, 3);
        assert!(!defaults.diff_whole_file);

        let updated = GuiBehaviorOptions {
            prune_during_fetch: true,
            match_tracking_branch: true,
            restore_tabs: false,
            trust_modification_time: true,
            warn_detached_commit: false,
            diff_context_lines: 17,
            diff_whole_file: true,
            show_untracked: true,
            autosize_file_lists: true,
            textconv: true,
            user_name: String::new(),
            user_email: String::new(),
            merge_tool: String::new(),
            diff_opts: String::new(),
            browser_command: String::new(),
            new_branch_template: String::new(),
            spelling_dictionary: String::new(),
            commit_message_width: 75,
            merge_summary: false,
            merge_verbosity: 2,
            merge_diffstat: true,
        };
        repository.save_gui_behavior_options(&updated).unwrap();

        assert_eq!(repository.gui_behavior_options().unwrap(), updated);
        assert_eq!(
            repository.diff_options().unwrap(),
            DiffOptions {
                context_lines: 17,
                whole_file: true,
                ignore_whitespace: false,
            }
        );
        let invalid = GuiBehaviorOptions {
            diff_context_lines: 100,
            ..updated
        };
        assert!(repository.save_gui_behavior_options(&invalid).is_err());
        assert_eq!(
            repository
                .gui_behavior_options()
                .unwrap()
                .diff_context_lines,
            17
        );
    }

    #[test]
    fn global_gui_behavior_options_round_trip_without_touching_repository_scope() {
        let temp = TempRepository::new();
        temp.git(["init", "-q"]);
        let repository = Repository::open(&temp.path).unwrap();
        let defaults = repository.global_gui_behavior_options().unwrap();
        assert_eq!(defaults.diff_context_lines, 3);
        assert_eq!(defaults.commit_message_width, 75);

        let updated = GuiBehaviorOptions {
            spelling_dictionary: "global-test-dictionary".to_owned(),
            ..defaults.clone()
        };
        let result = repository.save_global_gui_behavior_options(&updated);
        let read = repository.global_gui_behavior_options();
        let local = repository.config_string("gui.spellingdictionary");
        // The isolated global file is shared by parallel tests, so remove everything written.
        for key in [
            "gui.pruneduringfetch",
            "gui.trustmtime",
            "gui.warndetachedcommit",
            "gui.diffcontext",
            "gui.diffwholefile",
            "gui.displayuntracked",
            "gui.autosizefilelists",
            "gui.textconv",
            "merge.summary",
            "merge.diffstat",
            "merge.verbosity",
            "gui.commitmsgwidth",
            "gui.spellingdictionary",
        ] {
            temp.git(["config", "--global", "--unset-all", key]);
        }
        result.unwrap();
        assert_eq!(read.unwrap(), updated);
        assert_eq!(local.unwrap(), None);
    }

    #[test]
    fn gui_fonts_parse_tk_specifications_and_round_trip_globally() {
        let parsed = GuiFont::parse(
            r#"-family {Cascadia Mono} -size -14 -weight bold -slant italic -underline 0"#,
            GuiFont::diff_default(),
        )
        .unwrap();
        assert_eq!(
            parsed,
            GuiFont {
                family: "Cascadia Mono".to_owned(),
                size: -14,
                bold: true,
                italic: true,
            }
        );
        assert!(GuiFont::parse("-family Arial -size 99", GuiFont::ui_default()).is_err());
        assert!(GuiFont::parse("-family {Arial", GuiFont::ui_default()).is_err());

        let temp = TempRepository::new();
        temp.git(["init", "-q"]);
        let repository = Repository::open(&temp.path).unwrap();
        let ui = GuiFont {
            family: r#"Quote "Sans""#.to_owned(),
            size: 11,
            bold: false,
            italic: true,
        };
        let result = repository.save_gui_fonts(&ui, &parsed);
        let read = repository.gui_fonts();
        for key in ["gui.fontui", "gui.fontdiff"] {
            temp.git(["config", "--global", "--unset-all", key]);
        }
        result.unwrap();
        assert_eq!(read.unwrap(), (ui, parsed));
        assert_eq!(
            repository.gui_fonts().unwrap(),
            (GuiFont::ui_default(), GuiFont::diff_default())
        );
    }

    #[test]
    fn gui_window_state_and_commit_draft_backups_round_trip() {
        let temp = TempRepository::new();
        temp.git(["init", "-q"]);
        let repository = Repository::open(&temp.path).unwrap();
        let geometry = GuiWindowGeometry {
            x: 123,
            y: -45,
            width: 1200,
            height: 700,
        };
        repository
            .save_gui_window_state(
                geometry,
                true,
                Some(GuiPaneGeometry {
                    file_column: 360,
                    staged_height: 240,
                }),
            )
            .unwrap();
        assert_eq!(repository.gui_window_geometry().unwrap(), Some(geometry));
        assert!(repository.gui_window_maximized().unwrap());
        assert_eq!(
            repository.gui_pane_geometry().unwrap(),
            Some(GuiPaneGeometry {
                file_column: 360,
                staged_height: 240,
            })
        );
        assert_eq!(
            Repository::parse_gui_window_geometry("800x600-12+34")
                .unwrap()
                .x,
            -12
        );
        repository.save_commit_draft_backup("first").unwrap();
        repository.save_commit_draft_backup("second").unwrap();
        assert_eq!(
            repository.load_commit_draft_backup().unwrap().as_deref(),
            Some("second")
        );
        assert_eq!(
            fs::read_to_string(repository.git_dir.join("GITGUI_BCK")).unwrap(),
            "first"
        );
        repository.save_commit_draft_backup("").unwrap();
        assert!(repository.load_commit_draft_backup().unwrap().is_none());
    }

    #[test]
    fn file_list_autosizing_defaults_on_and_honors_repository_config() {
        let temp = TempRepository::new();
        temp.git(["init", "-q"]);
        let repository = Repository::open(&temp.path).unwrap();

        assert!(repository.autosize_file_lists().unwrap());
        temp.git(["config", "gui.autosizefilelists", "false"]);
        assert!(!repository.autosize_file_lists().unwrap());
        temp.git(["config", "gui.autosizefilelists", "true"]);
        assert!(repository.autosize_file_lists().unwrap());
    }

    #[test]
    fn blame_copy_settings_respect_defaults_local_values_and_limits() {
        let temp = TempRepository::new();
        temp.git(["init", "-q"]);
        let repository = Repository::open(&temp.path).unwrap();
        assert_eq!(repository.blame_copy_options().unwrap(), (false, 40));
        temp.git(["config", "gui.fastcopyblame", "true"]);
        temp.git(["config", "gui.copyblamethreshold", "87"]);
        assert_eq!(repository.blame_copy_options().unwrap(), (true, 87));
        temp.git(["config", "gui.copyblamethreshold", "19"]);
        assert!(repository.blame_copy_options().is_err());
    }

    #[test]
    fn blame_history_context_builds_date_window_arguments() {
        let temp = TempRepository::new();
        temp.git(["init", "-q"]);
        temp.git(["config", "user.name", "Rust Git GUI Test"]);
        temp.git(["config", "user.email", "rust-git-gui@example.invalid"]);
        fs::write(temp.path.join("tracked.txt"), "content\n").unwrap();
        temp.git(["add", "tracked.txt"]);
        temp.git(["commit", "-qm", "initial"]);
        let repository = Repository::open(&temp.path).unwrap();
        assert_eq!(repository.blame_history_context().unwrap(), 7);
        temp.git(["config", "gui.blamehistoryctx", "14"]);
        let hash = String::from_utf8(repository.git_output(["rev-parse", "HEAD"]).unwrap().stdout)
            .unwrap();
        let hash = hash.trim();
        let arguments = repository.blame_history_arguments(hash).unwrap();
        assert_eq!(arguments[0], format!("--select-commit={hash}"));
        assert!(arguments[1].starts_with("--after=@"));
        assert!(arguments[2].starts_with("--before=@"));
        assert_eq!(&arguments[3..], [hash, "HEAD"]);
        let (radius, commits) = repository.blame_history_commits(hash).unwrap();
        assert_eq!(radius, 14);
        assert!(commits.iter().any(|commit| commit.hash == hash));
        assert!(commits.iter().any(|commit| commit.subject == "initial"));
        temp.git(["config", "gui.blamehistoryctx", "301"]);
        assert!(repository.blame_history_context().is_err());
    }

    #[test]
    fn tab_size_respects_repository_configuration_and_limits() {
        let temp = TempRepository::new();
        temp.git(["init", "-q"]);
        let repository = Repository::open(&temp.path).unwrap();
        assert_eq!(repository.tab_size().unwrap(), 8);
        temp.git(["config", "gui.tabsize", "4"]);
        assert_eq!(repository.tab_size().unwrap(), 4);
        temp.git(["config", "gui.tabsize", "0"]);
        assert!(repository.tab_size().is_err());
    }

    #[test]
    fn git_diagnostic_preserves_non_utf8_bytes_in_error_text() {
        let text = git_diagnostic(b"fatal: bad \xff token\n");
        assert!(text.contains("fatal: bad"));
        assert!(text.contains("ff"));
        assert!(text.contains("[diagnostic bytes:"));
    }

    #[test]
    fn commit_message_width_respects_repository_configuration_and_limits() {
        let temp = TempRepository::new();
        temp.git(["init", "-q"]);
        let repository = Repository::open(&temp.path).unwrap();
        assert_eq!(repository.commit_message_width().unwrap(), 75);
        temp.git(["config", "gui.commitmsgwidth", "90"]);
        assert_eq!(repository.commit_message_width().unwrap(), 90);
        temp.git(["config", "gui.commitmsgwidth", "100"]);
        assert!(repository.commit_message_width().is_err());
    }

    #[test]
    fn new_branch_template_reads_effective_configuration() {
        let temp = TempRepository::new();
        temp.git(["init", "-q"]);
        let repository = Repository::open(&temp.path).unwrap();
        assert_eq!(repository.new_branch_template().unwrap(), "");
        temp.git(["config", "gui.newbranchtemplate", "feature/"]);
        assert_eq!(repository.new_branch_template().unwrap(), "feature/");
    }

    #[test]
    fn browser_command_reads_effective_configuration() {
        let temp = TempRepository::new();
        temp.git(["init", "-q"]);
        temp.git(["config", "--local", "gui.browser", ""]);
        let repository = Repository::open(&temp.path).unwrap();
        assert_eq!(repository.browser_command().unwrap(), "");
        temp.git(["config", "gui.browser", "browser --new-window"]);
        assert_eq!(
            repository.browser_command().unwrap(),
            "browser --new-window"
        );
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
        assert!(repository.push_current_branch("origin", false).is_err());
        repository
            .push_current_branch_with_options_cancellable(
                "origin",
                false,
                true,
                &CancellationToken::default(),
            )
            .unwrap();
        repository.fetch("origin", false).unwrap();
        assert_eq!(repository.snapshot().unwrap().upstream.unwrap().behind, 0);

        let (_, _, gone) =
            parse_status_v2(b"# branch.head main\0# branch.upstream origin/main\0").unwrap();
        assert!(gone.unwrap().gone);
    }

    #[test]
    fn pushes_multiple_selected_branches_to_local_remote_with_tag_and_thin_options() {
        let remote = TempRepository::new();
        remote.git(["init", "-q", "--bare"]);
        let local = TempRepository::new();
        local.git(["init", "-q"]);
        local.configure_identity();
        fs::write(local.path.join("one.txt"), "one\n").unwrap();
        local.git(["add", "one.txt"]);
        local.git(["commit", "-qm", "initial"]);
        local.git(["branch", "feature"]);
        local.git(["tag", "-am", "release", "v1"]);
        let repository = Repository::open(&local.path).unwrap();
        repository
            .push_branches_cancellable(
                &remote.path.to_string_lossy(),
                &["master".to_owned(), "feature".to_owned()],
                true,
                true,
                false,
                &CancellationToken::default(),
            )
            .unwrap();
        assert_eq!(
            String::from_utf8_lossy(
                &git_command()
                    .args([
                        "--git-dir",
                        &remote.path.to_string_lossy(),
                        "for-each-ref",
                        "--format=%(refname)"
                    ])
                    .output()
                    .unwrap()
                    .stdout
            ),
            "refs/heads/feature\nrefs/heads/master\nrefs/tags/v1\n"
        );
        assert!(
            repository
                .push_branches_cancellable(
                    &remote.path.to_string_lossy(),
                    &["missing".to_owned()],
                    false,
                    false,
                    false,
                    &CancellationToken::default(),
                )
                .is_err()
        );
    }

    #[test]
    fn cancelled_network_operations_do_not_start_git() {
        let remote = TempRepository::new();
        remote.git(["init", "-q", "--bare"]);
        let temp = TempRepository::new();
        temp.git(["init", "-q"]);
        temp.configure_identity();
        fs::write(temp.path.join("tracked.txt"), "initial\n").unwrap();
        temp.git(["add", "tracked.txt"]);
        temp.git(["commit", "-qm", "initial"]);
        temp.git(["remote", "add", "origin", remote.path.to_str().unwrap()]);
        let repository = Repository::open(&temp.path).unwrap();
        let cancellation = CancellationToken::default();
        cancellation.cancel();
        assert_eq!(
            repository
                .fetch_cancellable("origin", false, &cancellation)
                .unwrap_err()
                .kind(),
            io::ErrorKind::Interrupted
        );
        assert_eq!(
            repository
                .pull_fast_forward_cancellable(&cancellation)
                .unwrap_err()
                .kind(),
            io::ErrorKind::Interrupted
        );
        assert_eq!(
            repository
                .push_current_branch_cancellable("origin", true, &cancellation)
                .unwrap_err()
                .kind(),
            io::ErrorKind::Interrupted
        );
        assert!(repository.snapshot().unwrap().upstream.is_none());
        assert!(repository.remote_tracking_branches().unwrap().is_empty());
        let output = git_command()
            .arg(format!("--git-dir={}", remote.path.display()))
            .arg("for-each-ref")
            .current_dir(&remote.path)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(output.stdout.is_empty());
    }

    #[test]
    fn reads_and_runs_configured_gui_tools_with_base_branch_and_environment() {
        let temp = TempRepository::new();
        temp.git(["init", "-q"]);
        temp.configure_identity();
        fs::write(temp.path.join("tracked.txt"), "contents\n").unwrap();
        temp.git(["add", "tracked.txt"]);
        temp.git(["commit", "-qm", "initial"]);
        temp.git(["branch", "production"]);
        temp.git(["config", "gui.basebranches", "trunk production master main"]);
        temp.git([
            "config",
            "guitool.check-@BASE@.cmd",
            "printf '%s|%s|%s|%s|%s' \"$GIT_GUITOOL\" \"$FILENAME\" \"$CUR_BRANCH\" \"$ARGS\" \"$REVISION\"",
        ]);
        temp.git(["config", "guitool.check-@BASE@.confirm", "true"]);
        temp.git(["config", "guitool.check-@BASE@.needsfile", "yes"]);
        temp.git(["config", "guitool.check-@BASE@.noconsole", "false"]);
        temp.git(["config", "guitool.check-@BASE@.norescan", "1"]);
        temp.git(["config", "guitool.check-@BASE@.argprompt", "Arguments"]);
        temp.git(["config", "guitool.check-@BASE@.revprompt", "Revision"]);
        temp.git(["config", "guitool.check-@BASE@.revunmerged", "on"]);
        temp.git(["config", "guitool.check-@BASE@.title", "Check base"]);
        temp.git([
            "config",
            "guitool.check-@BASE@.prompt",
            "Run the base check",
        ]);

        let repository = Repository::open(&temp.path).unwrap();
        assert_eq!(
            repository.base_branch().unwrap().as_deref(),
            Some("production")
        );
        let tools = repository.gui_tools().unwrap();
        let tool = tools
            .iter()
            .find(|tool| tool.name == "check-@BASE@")
            .unwrap();
        assert_eq!(tool.name, "check-@BASE@");
        assert!(tool.confirm && tool.needs_file && tool.no_rescan);
        assert!(!tool.no_console);
        assert_eq!(tool.title.as_deref(), Some("Check base"));
        assert_eq!(tool.prompt.as_deref(), Some("Run the base check"));
        assert_eq!(tool.arg_prompt.as_deref(), Some("Arguments"));
        assert_eq!(tool.rev_prompt.as_deref(), Some("Revision"));
        assert!(tool.rev_unmerged);

        let command = tool.command.replace("@BASE@", "production");
        let output = repository
            .run_gui_tool(
                tool,
                &command,
                "deleted file.txt",
                "deleted file.txt",
                "feature",
                "two words",
                "HEAD^",
            )
            .unwrap();
        assert!(output.status.success());
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            "check-@BASE@|deleted file.txt|feature|two words|HEAD^"
        );

        temp.git(["config", "gui.basebranches", "missing"]);
        assert_eq!(repository.base_branch().unwrap(), None);
    }

    #[test]
    fn adds_lists_and_removes_repository_gui_tools() {
        let temp = TempRepository::new();
        temp.git(["init", "-q"]);
        let repository = Repository::open(&temp.path).unwrap();
        assert!(repository.unmerged_revisions().unwrap().is_empty());
        let tool = GuiTool {
            name: "checks/unit".to_owned(),
            command: "git status --short".to_owned(),
            title: Some("Unit check".to_owned()),
            prompt: Some("Run the unit check?".to_owned()),
            confirm: true,
            needs_file: true,
            no_console: true,
            no_rescan: true,
            arg_prompt: Some("Extra arguments".to_owned()),
            rev_prompt: Some("Revision".to_owned()),
            rev_unmerged: true,
        };

        repository.add_gui_tool(&tool, false).unwrap();
        let scope = repository
            .gui_tool_config_scopes()
            .unwrap()
            .into_iter()
            .find(|scope| scope.name == tool.name)
            .unwrap();
        assert!(scope.local);
        assert!(!scope.global && !scope.system);
        assert_eq!(
            repository
                .gui_tools()
                .unwrap()
                .into_iter()
                .find(|configured| configured.name == tool.name)
                .unwrap(),
            tool
        );
        assert!(repository.add_gui_tool(&tool, false).is_err());

        repository.remove_gui_tool(&tool.name).unwrap();
        assert!(
            !repository
                .gui_tool_config_scopes()
                .unwrap()
                .iter()
                .any(|scope| scope.name == tool.name)
        );
        assert!(
            !repository
                .gui_tools()
                .unwrap()
                .iter()
                .any(|configured| configured.name == tool.name)
        );
    }

    #[test]
    fn lists_only_refs_with_commits_not_merged_into_head() {
        let temp = TempRepository::new();
        temp.git(["init", "-q", "-b", "main"]);
        temp.configure_identity();
        fs::write(temp.path.join("tracked.txt"), "base\n").unwrap();
        temp.git(["add", "tracked.txt"]);
        temp.git(["commit", "-qm", "initial"]);
        temp.git(["switch", "-q", "-c", "merged"]);
        fs::write(temp.path.join("merged.txt"), "merged\n").unwrap();
        temp.git(["add", "merged.txt"]);
        temp.git(["commit", "-qm", "merged change"]);
        temp.git(["switch", "-q", "main"]);
        temp.git(["merge", "-q", "--no-ff", "merged", "-m", "merge branch"]);
        temp.git(["switch", "-q", "-c", "unmerged", "HEAD^"]);
        fs::write(temp.path.join("unmerged.txt"), "unmerged\n").unwrap();
        temp.git(["add", "unmerged.txt"]);
        temp.git(["commit", "-qm", "unmerged change"]);
        temp.git(["tag", "unmerged-tag"]);
        temp.git(["switch", "-q", "main"]);

        let revisions = Repository::open(&temp.path)
            .unwrap()
            .unmerged_revisions()
            .unwrap();
        assert!(revisions.contains(&"refs/heads/unmerged".to_owned()));
        assert!(revisions.contains(&"refs/tags/unmerged-tag".to_owned()));
        assert!(!revisions.contains(&"refs/heads/main".to_owned()));
        assert!(!revisions.contains(&"refs/heads/merged".to_owned()));
    }

    #[test]
    fn signed_tag_creation_requires_signing_and_never_falls_back_to_unsigned() {
        let temp = TempRepository::new();
        temp.git(["init", "-q"]);
        temp.configure_identity();
        temp.git(["commit", "--allow-empty", "-qm", "initial"]);
        let missing_signer = temp.path.join("missing-gpg-program");
        temp.git(["config", "gpg.format", "openpgp"]);
        temp.git(["config", "gpg.program", missing_signer.to_str().unwrap()]);
        temp.git(["config", "user.signingkey", "test-signing-key"]);

        let repository = Repository::open(&temp.path).unwrap();
        assert!(
            repository
                .create_signed_tag("release/signed", "HEAD", "release notes")
                .is_err()
        );
        assert!(repository.tags().unwrap().is_empty());
        assert!(
            repository
                .create_signed_tag("release/empty", "HEAD", " ")
                .is_err()
        );
        assert!(repository.tags().unwrap().is_empty());
    }

    #[test]
    fn signed_commit_failure_never_falls_back_to_unsigned_commit() {
        let temp = TempRepository::new();
        temp.git(["init", "-q"]);
        temp.configure_identity();
        temp.git(["commit", "--allow-empty", "-qm", "initial"]);
        let repository = Repository::open(&temp.path).unwrap();
        let initial_head = repository.recent_commits(1).unwrap()[0].hash.clone();
        fs::write(temp.path.join("signed.txt"), "signed contents\n").unwrap();
        temp.git(["add", "signed.txt"]);
        temp.git(["config", "commit.gpgsign", "true"]);
        temp.git(["config", "gpg.format", "openpgp"]);
        temp.git(["config", "user.signingkey", "test-signing-key"]);
        temp.git([
            "config",
            "gpg.program",
            temp.path.join("missing-gpg-program").to_str().unwrap(),
        ]);

        let error = repository.commit("must be signed", false).unwrap_err();
        assert!(error.to_string().contains("commit changes"));
        assert_eq!(repository.recent_commits(1).unwrap()[0].hash, initial_head);
        assert_eq!(repository.status().unwrap().len(), 1);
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
        let merge_message = snapshot.merge_message.unwrap();
        assert!(
            merge_message.starts_with("Merge branch 'feature'"),
            "unexpected merge message: {merge_message:?}"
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
