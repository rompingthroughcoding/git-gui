# Git GUI - A graphical user interface for Git

Git GUI allows you to use the [Git source control management
tools](https://git-scm.com/) via a GUI. This includes staging, committing,
adding, pushing, etc. It can also be used as a blame viewer, a tree browser,
and a citool (make exactly one commit before exiting and returning to shell).
More details about Git GUI can be found in its manual page by either running
`man git-gui`, or by visiting the [online manual
page](https://git-scm.com/docs/git-gui).

Git GUI was initially written by Shawn O. Pearce, and is distributed with the
standard Git installation.

## Build and run on Windows

Run `build.bat` from the repository root to build the default Win32 debug
binary. Extra arguments are forwarded to Cargo, for example
`build.bat --locked`. Run `run.bat` with no arguments to open this repository,
or pass one or more repository paths to open them as tabs. If Cargo is missing,
`build.bat` asks before downloading and running the official rustup installer
with the stable minimal Rust toolchain. For an MSVC Rust toolchain, it also
configures installed Visual Studio C++ build tools and a Windows SDK, or asks
before installing Visual Studio 2022 Build Tools using `winget`. Installation
may require administrator approval and a restart.

## File-list autosizing

The Unstaged and Staged file lists automatically share the left column
according to their contents. The column fits the longest displayed path,
with a minimum width of 300 pixels or 20% of the available window width,
whichever is larger, and a maximum of 40%. In narrow windows, the 40%
maximum takes precedence so the diff area retains its space.
Up/down navigation explicitly synchronizes the diff preview with the selected
file, matching upstream git-gui rather than relying on listbox notification
timing.

Dragging a divider pins its position for that repository tab for the
session; native double-click handling resumes autosizing for that divider.
Disable **Autosize file
lists** in Options (`gui.autosizefilelists`) to use fixed dividers.
Restored Win32 pane splits are clamped so both file lists retain enough height
for at least three rows.
Window resizing clips parent-window erasure away from child controls and repaints
the colored headers through their own owner-draw path, so headers, tabs, and
owner-drawn file rows do not disappear at intermediate sizes.
Win32 now measures the longest status path with the configured UI font and
applies the same 40%-capped result as egui. A manual drag pins that width;
double-clicking the divider resumes content autosizing.
The same automatic behavior now splits Unstaged and Staged vertically according
to their visible row counts, while retaining at least three rows in each pane.
Dragging either divider pins that split independently; double-click resumes its
automatic sizing.

The status bar shows a native progress indicator only while operations are
active; no empty indicator is displayed when idle.
Unstaged and staged rows show one Git status badge (`M`, `A`, `D`, `?`, etc.)
followed by the path; the badge color and letter are the status, so decorative
glyphs are not duplicated.
The Win32 file lists are virtual: `LBS_NODATA` stores only the item count in
each native listbox, retains row labels in the repository state, and draws only
visible owner-drawn rows. This avoids thousands of `LB_ADDSTRING` messages and
duplicate native string storage when opening large changed sets.
Independent refresh reads (snapshot, refs, remotes, history, tags, options,
comment prefix, and amend metadata) run concurrently in the refresh worker, so
process startup costs overlap instead of serializing on the UI thread.
Repository rescans use determinate progress with completed/total repository
counts, matching the fork's scan-by-scan visibility; ordinary Git operations
retain an indeterminate marquee. The Win32 diff gutter is owner-drawn: like
Tcl's `ui_diff_ln` it uses `gui.fontdiff` on `#f0f0f0` with `#888888` numbers,
is 11 diff-font columns plus 4-pixel padding wide (at most a third of the diff
pane), and paints each number at its diff line's exact pixel position, so it
stays aligned through partial-line wheel scrolling and bold hunk headers.
Labels are rebuilt once whenever the diff text changes (not on every scroll),
stop at the diff's text area above its horizontal scroll bar, and are blank for
hunk headers, `\ No newline at end of file`, and non-diff messages.
Unified diffs larger than 256 KiB automatically use an owner-drawn virtual
list. It preserves colored diff rows, line numbers, copy, search, navigation,
and selected hunk/line operations while keeping Rich Edit for ordinary diffs.
Formatted diffs with more than 1,024 ranges use the same virtual renderer
unless Rich Edit RTF streaming is active, in which case the limit is 4,096.
Virtual side-by-side rows have independently colored original and updated
columns, avoiding thousands of native Rich Edit selection-format calls.
Virtual rows honor repository `gui.tabsize` values, and side-by-side columns
expand tabs so the separator stays aligned. Under Windows high contrast, native,
RTF, and virtual rows use the system window colors, like the owner-drawn file
lists.
Selecting many virtual rows resolves partial-staging lines in one pass over the
diff, so Select All remains responsive on very large diffs. Virtual diffs also
show hunk-header tooltips, highlight every visible search occurrence while
identifying the active occurrence count, and retain the clickable whole-file
overview map for jumping to hunks.
For paired replacement lines, virtual rows retain the exact changed character
ranges and paint only those spans, matching Rich Edit's inline word highlighting
while unpaired additions/removals continue to use full-row styling.
Virtual `LBS_NODATA` rows provide list item text on demand to UI Automation and
MSAA, including hunk/change type and source line numbers, without duplicating
native list strings. Both diff views are named "Diff" for screen readers, and
virtual rows are also named through Dynamic Annotation so Narrator reads the
same description. Keyboard focus is painted explicitly on the current row, Alt+3
focuses whichever diff view is active, and focus returns to the previous pane
after switching windows.
Dragging without a modifier, Ctrl+drag, or Shift+Arrow/Home/End/Page Up/Page
Down selects exact rendered text across virtual rows, including Unicode
characters. Shift+click/drag extends an existing character selection, and
Ctrl+Left/Right moves by words. Ctrl+Home/End moves to the document boundaries,
double-click selects a word, and triple-click selects the line.
A single click remains row selection for partial staging and revert operations.
Ctrl+C copies the selected substring (Ctrl+A selects every row), and Shift+wheel
scrolls horizontally. Dragging past the top or bottom edge autoscrolls.
Rich Edit 5 RTF streaming is automatic for format-heavy ordinary diffs and
preserves the configured diff font/effects. Set `GIT_GUI_RUST_STREAM_RTF=0` to
force character formatting, or `1` to force RTF for any ordinary diff. The
streaming path falls back to character formatting if streaming fails.
The diff-header Renderer button cycles the persisted Win32 setting through
Auto, RTF, and Virtual modes and immediately rerenders the current diff. The
same setting is available from the Commit menu. Auto retains the adaptive
thresholds, RTF always uses Rich Edit streaming, and Virtual always uses the
owner-drawn renderer. The choice is stored globally as `gui.diffrenderer`.
`Copy All` copies the original unified patch while a side-by-side renderer is
active. Switching renderers retains the current character selection and line
position, and virtual row names announce whether a row is selected for staging
or contains a text selection.
The gold diff header matches Tcl with a live status description, `File:`, and a
blue full-path link before the Previous/Next Change controls. Status
descriptions are shared with the egui frontend. Left-click opens the selected
file with the platform's associated application; right-click exposes Copy Path,
Copy Unix Path, and Open. Middle-click retains native/Unix path copying. These
headers remain owner-drawn so their salmon, green, and gold backgrounds repaint
reliably at startup and after maximize/restore. Win32 UI Automation currently
classifies these five controls as images, although their accessible names still
contain the header text.
Deleted or otherwise missing working-tree files report a concise status error;
absolute and parent-traversal paths are rejected before opening.
The blue path uses an underlined UI font and hand cursor, matching Tcl's link
affordance.
Long Git errors remain available after the concise status-line message through
**Help > Last Git Error Details...**. The scrollable, read-only native dialog
preserves multiline stderr, invalid-byte diagnostics, and full database/tool
output without clipping it to the status control.

## Repository tabs

Use **Tabs** at the right of the tab strip to choose one grouping mode:

- **Repository** (the default): group a repository and its linked worktrees.
- **Story**: group tabs across repositories by their story number. Branches
  starting with `t/`, `story/`, `bug/`, or `task/`, followed by a positive
  number and either `-`, `_`, `/`, or the end of the name, are recognized.
  For example, `t/191750-fix` belongs to story 191750; arbitrary numbers in
  release or feature branch names are not treated as stories.
  Branch-to-story detection is part of the shared core so Win32 and any future
  frontend use identical rules. Work-item JSON and Azure CLI default-organization
  parsing and Azure CLI output decoding are shared there too, including title,
  state, description, acceptance criteria, reproduction steps, validated ADO
  organization URLs, UTF-8-first/Windows-1252 fallback, the read-only Azure CLI
  defaults lookup, and the timed work-item fetch itself. Production uses a
  45-second timeout and prefers the installed Azure CLI wrapper path directly;
  `AZURE_CLI_PATH` can select an exact existing executable for automation.
  Work-item IDs and organization URLs are validated before
  shell command construction. Injectable fake-CLI tests cover success, failure
  diagnostics, process-tree termination, and shell-metacharacter rejection.
- **None**: show individual tabs without group colors or collapse controls.

The separate **+** (expand all) and **-** (collapse all) buttons beside
**Tabs** apply to the current grouping mode, including linked repositories.
Both are disabled in **None** mode. Click a group's colored +/- icon to expand or collapse
just that group. A collapsed story shows its number and the number of hidden
tabs; expanded story tabs also identify their repository. Tabs without a
story remain individually visible at the end of the story view.

The native Win32 frontend provides the same per-tab story assignment through
**Repository > Story Assignment...** and a checked **Group Tabs by Story**
command. Story IDs are validated as positive digits without leading zeroes;
blank returns the tab to automatic branch detection. In story mode, Win32
labels and orders tabs by story with unassigned repositories last, preserves
the previous normal ordering, and reorders again when branch/story identity
changes during rescan. Manual drag/reorder is disabled while story order is
active. assignments, collapsed stories, and the selected mode survive Win32 session
restore. In story mode the active member represents its collapsed group as a
single `Story N (+count)` tab, with a stable colored stripe shared by members;
the tab context menu expands or collapses the group. Win32 groups through
compact tab representatives rather than separate header rows.
**Expand All Stories** and **Collapse All Stories** apply the same persisted
group state across every active story.
The mutually exclusive **Group Tabs by Repository** mode uses the shared Git
common directory to keep linked worktrees together independently of same-named
unrelated repositories. Its representative tabs can be collapsed and reopened
from the tab context menu; the normal manual order and story mode state remain
separate.

Right-click a tab for **Worktrees** or **Story assignment...**. In Win32 the
**Worktrees** submenu lists the repository's worktrees directly (path, then
branch; the active one is checked). Choosing one opens it as a tab, or switches
to it if it is already open. Bare, prunable, or missing worktrees are grayed out,
and **Manage Worktrees...** opens the full dialog. Shift+F10 or the Menu key
opens the same menu for the selected tab. A story
assignment applies to that worktree, overriding branch detection; save a
blank number to return to automatic detection. Detached HEAD tabs have no
automatic story. Assignments are saved globally by worktree path
(`gui.tabstory`); the selected grouping mode is saved as `gui.tabgrouping`.
Branch changes are reflected on rescan, and switching modes rereads all tabs'
branches without changing the active repository context.

The notebook tab strip remains visible even for a single repository, matching
the Tcl fork's persistent repository frame. The current branch is displayed as
plain header text below the repository path; branch checkout remains available
from the Branch menu rather than duplicating the Tcl layout with a bordered
selector. Tab width is measured from the longest visible label with a compact
minimum, matching Tcl's natural content width; very long labels are ellipsized
when the available strip is constrained. Visible tab labels use the short
repository/worktree name, exactly like the Tcl fork; branch and full-path
details remain in the header and tooltip. The tab strip keeps the Tcl-style
**Tabs**, expand, collapse, and **Rescan All** controls anchored at its right
edge.
When a story is detected, `Story: <id> - <title>` with **Details** and **Refresh**
shares the Repository/Branch metadata row, matching the Tcl fork. Narrow windows
move Story to a separate row rather than squeezing the controls.
Tabs now use content-sized labels instead of forcing every tab to the width of
the longest repository name. Grouped tabs use the Tcl fork's solid colored
repository/story badge; ungrouped tabs omit the badge.

Switching modes preserves the active tab. Each mode remembers its tab order
and collapsed groups for the current application session; switching back
restores that view. In **None** mode, drag tabs to arrange them freely.

### ADO story information

For tabs with a story number, the tooltip shows the story title and a short
description preview. A compact line beneath **Repository** shows the title
inside the tab in every grouping mode. Click the title to open its ADO card,
**Details** to expand the description and acceptance criteria, or **Refresh**
to fetch updated information. Tab labels remain short.

Lookups use the locally installed Azure CLI with its `azure-devops`
extension and existing authentication. They use the default ADO
**organization**, not a Git remote, team, or project:

```
az devops configure --defaults organization=https://dev.azure.com/ORG
```

There is no separate story-path setting in Git GUI. Restart Git GUI after
changing the Azure CLI organization default. Work item IDs are looked up at
organization scope, so a repository can live on GitHub or in another ADO
project. No credentials are stored by Git GUI. Windows uses Windows
PowerShell; other platforms require `pwsh` on `PATH`.

Fetches run in the background, sharing an in-memory session cache across
tabs with the same configured organization and story number. Nothing is
written to the repository or a metadata cache file. Lookup failures appear
in the header, tooltip, and Details panel; **Refresh** retries them. Each
Azure CLI command has a 45-second timeout. Missing CLI/extension,
authentication, and organization errors do not prevent normal Git use.
On Windows, a bundled Windows Script Host launcher supplies PowerShell's
console handles when Git GUI runs under Wish without a console.

The Win32 frontend resolves story IDs from each tab's branch and fetches
available ADO details on its background worker. Tab tooltips show loading,
success, or failure state, and **Repository > ADO Story Details...** retries
and displays the title, state, work-item ID, and description without blocking
the normal Git controls. Win32 still treats grouping and explicit story
assignment as egui-only workflows.

### Tab grouping tests

The experimental `rust\tools\win32-tab-integration.ps1` harness records isolated
Win32 session checks. Recorded failures force `passed=false` and a failing
invocation. Tab cycling and close checks use application commands, not physical
clicks; only reorder uses mouse gestures. Reorder checks preserve the active
repository and every tab's commit draft. Physical middle-click and transient
repaint behavior still need separate live verification.

Run `tclsh t/tab-grouping.tcl` with Tk available and Git's runtime commands
on `PATH` (on Windows, the same Git `usr/bin` and `ucrt64/bin` directories
used by `run.bat`). The tests use temporary repositories and an isolated
global Git configuration, including a full application startup and tab
context-switching check. They require a graphical session.

Run `tclsh t/story-details.tcl` for asynchronous metadata/UI tests with fake
responses, and `powershell -NoProfile -File t/story-details.ps1` on Windows
for isolated helper tests using a fake Azure CLI, including an actual desktop
Wish launch (Git's `wish.exe` must be on `PATH`). These do not contact ADO.
To explicitly validate the real CLI connection and UI metadata flow, run
`tclsh t/story-details.tcl --live <work-item-id>` with an accessible work item.

## Rust prototype

Both frontends read Git configuration as Tcl's `load_config` does: one
`git config --list` snapshot per repository (and one without include files for
`--local`/`--global`/`--system` reads) instead of one `git config` process per
setting. Reads are answered from the snapshot, with Git's output, until one of
its configuration files changes; writes made through the app discard it.
egui's background workers reuse the tab's opened repository, and a diff reads its
`diff` and `encoding` attributes with a single `git check-attr`.
Win32 refresh also batches local and remote-tracking ref enumeration into one
`for-each-ref` process. It reads the Azure CLI organization default only for a
tab with an effective story ID and no Azure DevOps remote, avoiding an
unrelated CLI launch on ordinary repository rescans.

The native Win32 frontend declares per-monitor v2 DPI awareness before it
creates windows and uses `IsDialogMessageW` for the main window and every
modal prompt loop. Tab/Shift+Tab, default/escape-style button navigation, and
child-control mnemonics therefore follow native Windows dialog behavior. The
binary embeds a Common Controls v6 manifest, so buttons and dialogs use the
themed Windows control appearance. Every main-window and modal-dialog control
uses the global `gui.fontui` font and the diff view and commit editor use
`gui.fontdiff`, as Tcl's `font_ui`/`font_diff` do. Layout derives control line
height from the Tk font descriptor itself rather than GDI's larger font-cell
extent. The title bar includes the
Rust package version. Tk font descriptors are
parsed with braces, quotes, bold and italic; positive sizes are points and
negative sizes are pixels, both scaled to the window's DPI. Without those
settings Win32 uses Segoe UI 9 and Consolas 10. The main-window layout is
measured in the active UI font: button widths come from their text, rows and
labels follow the font's line height, and toolbar rows wrap instead of clipping
when the window is narrow or the font is large. A per-monitor DPI change
recreates the fonts, accepts Windows' suggested window size, and lays the
window out again.

Like Tcl, the native window has a **Repository / Edit / Branch / Commit / Merge
/ Remote / Tools / Help** menu bar. Occasional actions live only there: Explore
Working Copy, Git Bash, Browse Branch Files, Blame Selected File, the two
Visualize History launchers, Options, Local Merge, remote Add/Remove/Delete
Branch, and tool Add/Remove. Each menu item reuses its toolbar command and is
greyed out exactly when that command is unavailable, so worker, merge and
selection rules are unchanged. The Edit menu's Undo, Cut, Copy, Paste, Delete
and Select All act on the focused text control. Abort Merge and the
Use Ours/Use Theirs/Mark Resolved/Show Base/Merge Tool buttons appear only
while a merge or conflict is in progress; they remain in the Merge menu
otherwise. Menu-only and dynamic submenu commands are admitted before
control-specific `WM_COMMAND` filtering and are dispatched exactly once; this
keeps recent-repository, configured-tool, and hidden menu actions in sync with
their toolbar handlers.
The Branch menu now also includes Tcl's **Rename...** and **Reset...**.
Rename selects an old local branch and a new name in a native dialog. Reset
confirms that all uncommitted changes will be lost (or that a merge will be
aborted), refuses while Amend is active, and runs the shared hard-reset API on
the worker. Rename/Delete revalidate the exact local refs before mutation, and
Reset refuses repositories without an initial commit.
The Repository menu provides Tcl's **Database Statistics**, **Compress
Database**, and **Verify Database** commands. Each runs on the Git worker and
presents Git's completed output in a read-only result dialog. Win32 accepts
multiple repository paths and shows them as native tabs; **Open Repository**
adds another tab through a chooser that lists recent repositories, accepts a
pasted or typed path, and retains a **Browse...** button. **Choose
Repositories...** opens multiple recent paths in one
background batch while retaining any successful selections. **Open Recent In
New Tab** is an attached cascading submenu populated from the open roots and
global `gui.recentrepo` entries, matching the original fork. Selecting a path
reuses an existing tab case-insensitively or opens a new repository through the
same asynchronous worker as Choose Repositories, so validation and opening
cannot block the native UI. Use **Pin / Unpin Repositories...** at the top of
that submenu to check multiple repositories, select a row and use **Move Up**
or **Move Down** to order the checked entries, then save them together.
Pinned entries appear with a checkmark instead of a text prefix. Click the
checkmark area next to a recent repository to pin or unpin it directly without
closing the menu; click the path to open it. The list is reordered the next
time the menu opens.
Pins persist in global `gui.pinnedrepo` entries, independently of the recent
history limit, and up to 100 repositories can be pinned. `Ctrl+Shift+O` opens
a compact direct picker for the same list. The multi-select Choose Repositories
dialog remains available
separately with `Ctrl+Shift+P`; its 820-by-600 default layout derives every
control size from the current UI font and live client area, so labels, paths,
buttons, path entry, **Browse...**, and scrollbars stay readable without
clipping while resizing. The single-repository chooser uses the same direct
path and browse controls.
Recent/chooser menu commands remain available while a focus-triggered refresh
is in progress; selecting a path cancels the stale preview/refresh work before
starting the repository worker. **Create New Repository** initializes
an absolute directory on the background Git worker. **Clone Existing
Repository** accepts a URL or local source, an absolute destination, Standard,
Full Copy, or Shared clone mode, and optional recursive submodule cloning.
Browse buttons select local clone sources and create/clone destination folders.
Completed repositories open as tabs while errors stay in the status line.
**Close Tab** removes the selected active tab or the tab hit by middle-click but
preserves the last remaining repository. Closing is allowed during background
refresh/diff work: stale preview results are invalidated before the tab is
removed, while mutating Git operations still protect the repository. Tabs can
be reordered by dragging or with their right-click menu. Closing preserves the
active tab's draft and session state before removal. Tabs are fixed at 320
pixels, use end ellipsis for long repository/branch labels, and retain the full
path and branch in their tooltip. The saved order is restored with the
session. Selected and inactive tabs use distinct fills and borders so adjacent
repositories remain visually separable. With no
explicit paths, the normal Win32 frontend
restores its saved repository session from
`%APPDATA%\GitGuiRust\win32-session.json`; citool remains isolated from that
session. The session also preserves each tab's current commit draft, Amend
state, and saved pre-Amend draft; older root-only session files remain valid.
Both v1 and v2 session files are accepted. v2 also restores each tab's last
known branch immediately so restored repository tabs remain distinguishable
without eagerly scanning every inactive repository. Only the active tab is
scanned at startup; other repositories refresh lazily when selected.
If the session file is malformed or saved repositories can no longer be
opened, Win32 reports the condition after refresh and falls back to the current
directory repository instead of aborting startup.
The Repository menu can move the active tab left or right; the revised order
is saved with the session. The same close/move actions are available by
right-clicking a repository tab. Tab labels include the current branch so
same-named repositories and linked worktrees remain distinguishable; hovering
a tab shows its full path and branch.
**Worktrees...** lists linked worktrees with branch, detached, locked, and
prunable status and opens a selected working tree as a repository tab. Missing
or prunable paths are rejected at open time.

Checking out a remote-tracking branch in Win32 creates a local branch with the
remote branch's name and configures it to track the selected ref. If that local
branch already exists, Win32 switches to it instead. Tags and revision
expressions continue to check out in detached `HEAD`, matching Git's explicit
revision workflow.
Win32 honors `gui.matchtrackingbranch`: selecting a remote-tracking branch
fills the Create branch name with its path after the remote name, and creating
that branch uses the selected remote ref as its upstream. The option is editable
at repository or global scope in Options.

The native Win32 frontend restores and saves per-repository window geometry
from `gui.geometry` and maximized state from `gui.wmstate`. Tcl geometry strings
are accepted, including the usual first-term format with positive or negative
coordinates and pane values. The second geometry term restores the file-column
width and the third restores the staged-list height; both are clamped to the
current usable window bounds. Dragging the vertical file-column divider or the
horizontal staged-list divider updates the layout live and the new pane values
are saved with the next close. Citool does not overwrite those normal window
settings. On close, Win32 maximized windows are temporarily restored
before reading geometry, then the stored `zoomed` state is retained. Minimized
windows do not overwrite saved geometry, and restored windows are clamped to
the nearest monitor's work area so stale or disconnected-monitor coordinates
cannot reopen the app off-screen.
Every modal dialog is centered on its parent but constrained to the nearest
monitor's work area. A dialog taller or wider than that work area is reduced to
fit, so modal controls are not placed partially off-screen after moving between
monitors or when using a large DPI/Ui-font combination.
The native main window uses Tcl's exact section labels—`Current Branch:`,
`Staged Changes (Will Commit)`, and `Unstaged Changes`—while counts remain in
the status line. The labels participate in the same font-measured layout as the
controls. The staged header uses Tcl's X11 `lightgreen` and the unstaged header
uses `lightsalmon`, both with black text.
Above the panes, the main window follows the fork's hierarchy with a blue underlined
`Repository: <full path>` summary and `Current Branch:` value sharing the same
compact metadata row. File-list rows use the measured UI line height plus a
small icon inset, rather than fixed oversized padding, matching Tcl's text
widget density. Statuses use compact page-document icons like Tcl rather than
large rounded colored tiles; their glyphs use a dedicated 10-pixel font so the
larger `gui.fontui` setting cannot clip or displace them. The five primary action buttons are compact, packed without inter-item
spacing, and directly beside the commit editor, matching Tcl's `pack` layout. The editor height is nine `gui.fontdiff` line heights rather than the larger UI-font line height. The branch label remains a normal text static so it is
both visibly painted and exposed as text to accessibility clients.
Remote/tag/tool controls remain in menus rather than extra toolbar rows.
Multi-repository tabs use a compact blue repository badge and natural content
width, with end ellipsis while retaining the full path and branch in the tooltip.
Native owner-drawn tabs reproduce Tcl's distinct `#ffffff` selected and
`#d9d9d9` unselected fills with subtle single-pixel gray borders. Polygon fills
do not receive an additional black GDI outline, keeping the strip visually quiet. Tab faces
are inset from each item rectangle to create Tcl-style gaps; selected faces
extend into the content edge while unselected tabs retain their bottom border.
The main window's unused space and pane sash use the system control background,
matching label backgrounds; file lists and editors retain their white content surfaces.
The faces use Tcl-like clipped upper corners and the tab control height matches
the item height exactly; item height uses the same Tk-derived font metric as the
strip rather than GDI's larger cell extent.
Tab and section-label metrics use compact Tk control padding (`line + 6` for the
tab strip and `line + 2` for labels), matching Tcl's Vista theme requests.
The tab strip starts 2px from the top and 4px from the left of the client area,
matching Tcl's notebook margins rather than floating below the menu bar.
The button-style tab strip is sized to the control's full item rectangle,
avoiding native overflow while retaining custom Tcl-shaped painting.
Tab faces carry their own borders. A single subtle separator spans the tab row,
including its right-side buttons, with space reserved above the metadata row.
Pane autosizing is suspended for the divider being dragged, so it follows the
pointer before the final position is pinned on release.
The combined diff frame uses a single subtle gray perimeter rather than a
contrasting dark/light bevel.
The file lists use the same single gray outline instead of recessed system
edges, keeping the narrow divider from looking like a double border.
The pane outlines and tab-row separator use gray (`#bfbfbf`);
Windows high-contrast mode retains system text-colored boundaries.
Without a history pane, the gold diff header and salmon Unstaged header start
at the same vertical position. Both file-list headers use owner-drawn colors,
including the green Staged header when its list is empty.
The strip reserves Tcl's 2px top margin and each tab uses 14px horizontal and
5px vertical label padding.
The colored Staged and Unstaged section labels use Tcl's small left text inset.
Repository, branch, and colored-header text now uses end ellipsis when the
available width is constrained instead of clipping mid-character.
History and commit text controls retain the native `WS_EX_CLIENTEDGE` themed
border; file lists and the combined diff pane use flat outlines with the same
surrounding padding.
The file pane extends independently to the status row, and its draggable right
divider is painted as a visible sash.
Both lists also expose native horizontal scrollbars with measured extents for
long paths, matching Tcl's text-widget overflow behavior. Icon and padding
contributions to the extent scale with the list window's DPI.
Selected file rows use Tcl's light-gray background and black text, including
the rendered status page. A focused list uses the active system-selection
blue/white pair, while inactive selections use Tcl's grayscale pair. Expanded
submodule child rows indent by one document-icon column.
Collapsed and expanded submodule markers occupy a dedicated left gutter instead
of being drawn inside the status document icon. The 14x15 reference icon and
its insets scale with window DPI.
The Recent Commits list has a measured horizontal extent for long subjects and
author names, matching Tcl's horizontally scrollable text views. Its row height
is measured from the same `gui.fontui` line metrics as the file lists.
The commit area follows Tcl's visible wording: **Stage Changed**, **Amend Last
Commit**, and a **Commit Message:** label above the editor.
The diff area has Tcl's gold **File:** path header. Selecting a file populates
the path and enables **Previous Change** and **Next Change**, which move between
hunk headers and wrap at either end of the diff.

The native commit editor also participates in Tcl's draft-backup flow. On
startup it restores the newer nonempty `GITGUI_MSG` or `GITGUI_BCK`; on normal
close it keeps the previous message in `GITGUI_BCK` and writes the current
draft to `GITGUI_MSG`. A successful commit clears both files. Citool remains
one-shot and does not save a normal-session draft on close.

The optional egui frontend is built with `cargo build --manifest-path
rust/Cargo.toml --features egui-ui`. The executable is
`rust/target/debug/git-gui-rust-egui` (`.exe` on Windows).
On Windows, the Rust test helpers launch Git without creating a console window.
The window title leads with the active repository name and updates when the
active tab changes.

The egui main window now follows the Tcl layout: **Unstaged Changes** has a
salmon header above the green **Staged Changes (Will Commit)** list, with the
diff on the right and a resizable commit-message area directly below it.
Counts remain in the status bar instead of being appended to the Tcl-style
file-list headers.
Drag the file-column, file-list, or commit-area dividers to adjust the panes.
The file-action controls keep a stable two-row layout: Stage, Unstage, and
Stage All first, then Unstage All and Discard.
File paths stay on single, compact rows and scroll horizontally rather than
wrapping. Clicking a row's blank space selects its file, including after scrolling;
clicking a file's status icon stages or unstages that file immediately, matching
Tcl's left-gutter icon click.
The commit action column contains **Rescan**, **Stage Changed**, **Sign Off**,
**Commit**, and **Push**, aligned below the message header beside the editor.
The column measures the longest label so DPI scaling cannot wrap **Stage
Changed** while preserving the surrounding pane geometry.
In Amend mode, the message header appends `Author: Name <email>` from `HEAD`.
The diff pane uses the configured `gui.fontdiff` size, exposes an inline
**Entire file** toggle, supports right-click hunk/line/context/search actions,
and offers local file open plus Azure DevOps file link open/copy from the gold
file header.
The bordered message editor keeps both scrollbars visible and long lines
unwrapped; short messages fit the viewport without unnecessary scrolling.
The file lists, diff, and message editor use light-gray scrollbar gutters that
reserve space rather than covering content, with darker thumbs on hover and drag.
Buttons and fields use compact, nearly square borders with blue hover/focus
outlines; menus have square corners instead of egui's rounded defaults.
The light background and compact controls are a visual-parity approximation,
not a pixel-identical native Tk skin. Branch, story-assignment, and remote
controls are grouped in menus. The repository path has its own single-line
header above the branch controls; long paths are truncated, with the full path
available on hover. **Current Branch** leads the controls on the next row.
**History...** and **Worktrees...** open a
separate activity window, keeping those features available without occupying
the diff pane; selecting a history entry still loads its diff in the main window.
In-app blame history uses fixed Date, Commit, Author, and Subject columns with
alternating rows; the attributed commit is highlighted and every row opens the
full commit message and patch.
Branch and remote selectors use nested menus. Selecting a branch or remote,
editing a new branch name, or toggling Prune keeps the parent menu open;
choosing an action or clicking outside dismisses it.

Without explicit paths, both frontends restore the last session by default;
**Options...** can disable this by saving `gui.restoretabs=false` globally.
The option applies on the next launch. The global `gui.maxrecentrepo` option
controls recent entries in Win32 and egui (0-100, default 10). Saved
recent-repository history is kept even when tab restoration is disabled.

The compact top strip uses bordered repository tabs (white for the active tab,
gray for inactive tabs). **Rescan All** and the **+**/**-** group controls sit
at the right; the group controls expand/collapse groups when grouping is
enabled, without closing repositories or discarding drafts.
In **None** grouping, tabs can be dragged to reorder them; the active tab is
preserved and the order is persisted with the session.
Groups stay on the same horizontally scrolling strip, with a stable
colored marker and a per-group expand/collapse button. A collapsed group keeps
its last selected repository (initially its first repository) available as a
representative tab showing the group and hidden-tab count.
**Tabs > Group by** offers **Repository** (the default for new sessions),
**Story**, and **None**, alongside **Close Tab**. Repository grouping uses the
shared Git directory, so linked worktrees stay together while unrelated
repositories with identical names stay separate. Story grouping can span
repositories; unassigned tabs remain individual. None shows every tab without
group colors or per-group controls; the shared **+**/**-** buttons are disabled.
Switching modes preserves the active tab
and drafts, refreshes repository status, and remembers each mode's collapse,
representative, and horizontal scroll state for the running app.
The selected mode is saved in the Rust session file, independently of Tcl's
`gui.tabgrouping`. Older Rust sessions retain their Story or ungrouped choice.
The **Repository** menu includes **Database Statistics**, **Compress Database**,
and **Verify Database**. The Branch menu supports Rename and confirmed Reset;
the Remote menu can confirm deletion of selected tracked remote branches. It
defaults to **Delete only if merged into** the current local branch (or another
branch selected from the menu); any unmerged selection blocks the push. Unchecking
the guard allows deletion after confirmation. Cancellation and stale cached refs
are checked before Git starts the remote delete push.
the option selects **Always** and skips merge checks.
`Ctrl+Click` toggles individual files, `Shift+Click` selects a file range, and
the Stage, Unstage, and Discard buttons apply to the full selection. In the
diff, `Shift+Click` selects a range of changed lines; Stage Lines and Unstage
Lines apply those changes from bottom to top so earlier line numbers remain
stable. Revert Lines discards the full selection in one confirmed transaction
and retains one Undo Last Revert token for that entire operation.
Right-clicking any repository tab offers **Worktrees...**, **Story
assignment...**, and **Close Tab**; middle-clicking a tab closes it, and
**Ctrl+Tab** / **Ctrl+Shift+Tab** cycle tabs. Tab tooltips include the branch
and any loaded ADO story summary/description preview.
**Repository** contains **Choose Repositories...** (`Ctrl+Shift+P`),
**Open Recent In New Tab** (`Ctrl+Shift+O`), direct path entry, **Rescan All
Tabs**, and **Options...**;
opening its menu and editing a path keeps the menu open until an action is
chosen. It also
provides **Explore Working Copy**, **Git Bash** on Windows, **Visualize
&lt;branch&gt;'s History**, and **Visualize All Branch History**. These launch
native tools in the active worktree without blocking the UI or changing Git
state.

Run `git-gui-rust-egui citool [--amend] [repository-path]` for single-commit
mode. It starts in the specified repository, or the current directory when
omitted, without restoring or overwriting saved tabs and recent repositories; the app exits with status 0 after the
first successful commit and status 1 if closed before committing. `--amend`
preloads the last commit message and enables amend mode. Other citool options
are not supported.
The default `git-gui-rust citool [--amend] [repository-path]` command has the
same supported forms. It opens the one-shot repository, optionally preloads and
checks Amend, then closes after the first successful commit. Closing before a
successful commit returns status 1; an unsupported option or extra repository
path fails before opening a window. The Win32 frontend has no session file, so
citool cannot restore or overwrite the egui tab/recent-repository session.
Run `git-gui-rust-egui browser [revision] path` to open the committed-file
browser directly, or `git-gui-rust-egui blame [--line=N] [revision] path` to
open blame for a committed file and scroll to its requested line. These
standalone modes use the current repository, load the requested revision
without changing the working tree, and do not restore or overwrite saved tabs.

During a merge, new commit drafts use the prepared merge message. Otherwise they
load `SQUASH_MSG`, falling back to `commit.template`. Git expands template paths, including
`~/`; relative paths are resolved from the active worktree. Templates and squash
messages keep literal comment lines, matching the customized Tcl message editor.
Rescanning updates or removes untouched prefills as their source changes, but
never replaces an edited draft or an amend message. Missing/unreadable configured
templates report an error without preventing status refresh or discarding drafts.
Template and squash-message files must be UTF-8; an empty `commit.template`
setting disables template loading.
After a successful commit, the next draft receives the current template.
Commit hooks still run normally through Git when committing, not when prefilling
the editor; a rejected commit keeps the edited draft.

If no repository can be opened at startup, it shows **Choose repositories**
instead of exiting. Use **Repository > Choose Repositories...** to open this
window while working. Select multiple recent repositories and choose
**Open Selected** to open them in tabs; the first selected repository becomes
active. Double-click
a recent repository to open only that one, or enter a path to an existing
repository. The list combines paths retained by the Rust session with Git
GUI's global `gui.recentrepo` entries. Failed paths are reported without
discarding the repositories that opened successfully. **Create New Repository**
initializes an absolute directory path; **Clone Existing Repository** accepts a
source and absolute destination, with optional recursive submodule cloning.
**Browse...** selects an existing directory for each path field; create a
directory in the system picker or type a new path when needed.
**Options...** edits the global maximum recent-repository count
(`gui.maxrecentrepo`, default 10; range 0–100), session restoration, and whether
untracked files appear in the changes list (`gui.displayuntracked`, default
true). **Staging of untracked files** follows `gui.stageuntracked` (**Ask** by
default; **Yes** and **No** are also available). **Stage All** follows this
policy; choosing tracked-only leaves untracked files unstaged. The global
`gui.diffcontext` setting controls diff context for all open and newly opened
repositories (default 3; range 0–99). **Always show entire file in diff**
(`gui.diffwholefile`) uses one whole-file hunk instead; saving a changed value
reloads selected previews. **Warn before committing on a detached HEAD**
(`gui.warndetachedcommit`, enabled by default) prevents an easy-to-lose commit
until the user confirms; repository-local configuration takes precedence.
**Prune tracking branches during fetch** (`gui.pruneduringfetch`, disabled by
default) initializes the Remote menu's **Prune** checkbox from the effective
repository/global setting; it can still be changed for the next fetch.
**Match tracking branch names when creating branches**
(`gui.matchtrackingbranch`) defaults branch creation to a selected
remote-tracking branch, uses its branch name, and configures it as upstream.
The Branch menu allows overriding this mode for the current action.
**Trust file modification timestamps** (`gui.trustmtime`, disabled by
default) skips the explicit pre-rescan index refresh performed otherwise.
Blame copy detection follows `gui.fastcopyblame` and
`gui.copyblamethreshold` (default 40, range 20–200), matching Tcl's thorough
versus changed-file-only copy search.
`gui.blamehistoryctx` controls the date window around a blamed commit (default 7
days, range 0–300). Right-click a blame commit and choose **Show Commit History**
to open gitk at that commit. A nonzero radius adds Git date bounds around the
commit's timestamp; zero leaves history unrestricted.
`gui.tabsize` controls tab spacing in diff and blame previews (default 8,
range 1–99). Repository-local settings override the global Options value.
Options also exposes Git's `merge.summary`, `merge.verbosity` (1–5, default 2),
and `merge.diffstat` settings; Git applies them during merges.
The merge-tool field writes `merge.tool`; repository overrides can be cleared to
inherit the global value. `merge.guitool` still takes precedence when present.
`gui.diffopts` adds quoted Git diff arguments to file previews and partial patch
generation. Options can set global and repository values; blank repository text
inherits the global value. Shell syntax is not executed, and the `--` path
separator is rejected.
`gui.commitmsgwidth` sets the commit editor's requested character width
(default 75, range 0–99); the Win32 layout measures this against the configured
diff font, matching Tcl instead of stretching the editor across the window.
Zero uses all available width. Long lines continue to use the horizontal
scrollbar.
`gui.newbranchtemplate` prefills the Branch menu's new-name field for repository
tabs. Options supports global and repository overrides; a blank repository
override inherits the global template.
`gui.browser` selects the command used for story links. Quoted executable paths
and arguments are supported; blank uses the platform's associated browser.
Options edits global and repository `user.name` / `user.email`; blank
repository values remove the override and inherit the effective global identity.
The repository Options pane duplicates Tcl's behavior controls for untracked
files, staging policy, file-list autosizing, diff context/whole-file mode,
textconv, detached-HEAD warnings, fetch pruning, tracking-branch matching,
trust-mtime, blame-copy detection/threshold, tab spacing and the merge summary,
verbosity and diffstat settings. These controls
display effective repository values. Saving a value equal to the current global
value removes its local override so later global changes continue to inherit.
The Options dialog's **Main font** and **Diff / Console font** controls edit
Tcl-compatible `gui.fontui` and `gui.fontdiff` descriptors. Family selectors
enumerate installed system families rather than a fixed Windows subset. Family
and point size changes apply immediately after Save; the running app also reloads the
configured size for line-number gutters and other monospace diff text. Quoted
and braced Tcl family names can be read without losing the configured family.
At normal widths the dialog retains Tcl's side-by-side panes. When the window
is too narrow for two readable columns, the panes stack vertically while the
footer remains pinned and the content continues to scroll.
Clone runs in the background without terminal prompts and can be cancelled;
check the destination for remaining files before retrying. Git credential
helpers may still require their own authentication UI. Clone types are
**Standard** (Git's default, using hardlinks when possible for local sources),
**Full Copy** (independent objects, with local optimizations disabled), and
**Shared** (local directory sources only, borrowing source objects). Shared is
not a backup: deleting branches or pruning objects in the source can corrupt
the clone. Use Full Copy when source independence is required.

The branch selector includes remote-tracking branches, marked **(remote)**,
for merging into the current branch. Switch and Delete remain local-only;
remote `HEAD` aliases are not listed. Fetch updates these cached refs.

The egui **Tools** menu reads configured `guitool.<name>.cmd` entries from
Git system, global, and repository configuration. **Add Tool...** creates a
tool in the repository or global configuration, and **Remove Tool...** can
remove repository/global tools but never system-defined tools. Use `/` in a
name to create nested submenus. Commands run in the active repository with
`GIT_GUITOOL`, `FILENAME`, `FILENAMES`, `CUR_BRANCH`, `ARGS`, and `REVISION`
environment variables. Tool output is captured in a window unless
`guitool.<name>.noconsole` is true; `norescan` suppresses the follow-up refresh.
`confirm`, `needsfile`, `noconsole`, `norescan`, `title`, `prompt`,
`argprompt`, and `revprompt` are configurable in the Add Tool dialog.
Revision prompts support a chooser; `revunmerged` limits its listed local
branches, remote-tracking branches, and tags to revisions not merged into the
current `HEAD`, while still allowing a revision expression to be entered.

`@BASE@` is replaced in tool names and commands by the first existing local
branch listed in `gui.basebranches`. The default priority is
`trunk production master main`. Tools containing `@BASE@` are hidden when none
of those base branches exists.

ASCII encoding labels (`ASCII`, `US-ASCII`, and `ANSI_X3.4-1968`) resolve to
UTF-8 for diff processing. This treats ASCII as its strict UTF-8 subset instead
of applying the WHATWG `windows-1252` Web-label alias, so repository
`.gitattributes` such as `encoding=US-ASCII` do not disable partial staging.
Invalid non-UTF-8 bytes still produce an explicit decode error.

**Previous Change** and **Next Change** navigate contiguous changed-line
blocks (`+`/`-` runs) across all hunks, skipping context lines and wrapping at
the ends like Tcl. Hunk headers remain part of the overview strip rather than
counting as change destinations.

The diff header shows the selected file's full native path, including for
deleted files. **Previous Change** and **Next Change** stay at the right;
long paths truncate to the remaining space and show their full text on hover.
Right-click the path for **Copy Path** or **Copy Unix Path**.
Middle-click copies the native path; double middle-click copies the path
with forward slashes on Windows. Paths are copied verbatim, without shell
quoting.

The diff uses tightly stacked, unwrapped lines and a continuous gray
line-number gutter; long lines remain accessible with horizontal scrolling.
Line numbers stay fixed when scrolling horizontally and move with their
corresponding lines when scrolling vertically. The mouse wheel also works
over the gutter.
Switching repository tabs immediately restores that tab's cached repository
path, branch, Story row, and commit-message label before the asynchronous
rescan starts, so controls from the previous tab never remain visible.
Assigning a Story ID manually starts the repository refresh first when the
remote is not itself Azure DevOps. This resolves the Azure CLI default
organization before launching the read-only ADO story lookup, so a GitHub repo
can still show the live Story title and Details/Refresh controls.
The Win32 message loop dispatches every queued non-dialog message, including
posted worker completions for refresh, diff, and ADO Story lookups; keyboard
translation remains limited to key-down messages. This prevents asynchronous
results from being removed from the queue while the UI remains at `Loading...`.
On Windows the Azure CLI path is resolved in this order: `AZURE_CLI_PATH`,
`%APPDATA%\\Azure\\az.cmd`, an `az.cmd` found on `PATH`, then bare `az`. For the
standard Microsoft installer layout, Win32 invokes the adjacent CLI2
`python.exe -IBm azure.cli` directly, avoiding `.cmd` path quoting and inherited
pipe issues. Other custom `.cmd` overrides retain the `cmd.exe /c call` fallback.
Closing a tab through middle-click, the tab context menu, or the Repository menu
uses the same cached restore for the newly active repository, including its
commit draft and Amend state.
Native tab commands now route through the same handlers for Story Details,
Repository grouping, and group Expand/Collapse. Grouping transitions
immediately recalculate which `+` and `-` controls are enabled, including
linked worktree groups. Middle-click close is deferred to the parent window so
the tab control is never rebuilt inside its own subclass callback.
**Ctrl+F** opens a compact Find bar below the diff without shifting its top
line; **Escape** hides it. **Previous Match**/**Next Match** and
**Shift+F7**/**F7** navigate the case-insensitive matches.

File and commit diffs honor `gui.textconv` (enabled by default) and configured
Git `diff.<driver>.textconv` converters selected by attributes. Converted file
previews are labeled read-only for partial edits: stage or unstage the whole
file instead. Line/hunk staging, unstaging, and reverts are disabled in the UI
and rejected by the core API, including untracked files. Set `gui.textconv=false`
to view raw diffs and use partial edits on regular text. Partial mutations always
generate raw patches, never converter output. Converter/configuration errors are
shown rather than silently falling back to another representation.
Blame and parent-line navigation honor the same setting and consistently use
converted line numbers when a converter is enabled.
The Options dialog exposes the global textconv toggle; saving a changed value
reloads selected diff previews. Repository-local `gui.textconv` settings still
take precedence.
File diff previews default to UTF-8. The diff toolbar's **Encoding** selector can temporarily override the selected
file's encoding for the current app session. Choices include UTF-8, Windows-1252,
Windows-1255, Shift_JIS, and ISO-8859-1. **Default (Git/config)** removes that
override. Overrides change previews only and keep partial actions disabled.
Set `gui.encoding` for a repository-wide
preview encoding, or override it with an `encoding` attribute in `.gitattributes`
(for example `*.txt encoding=windows-1252`). ASCII-compatible encodings recognized
by `encoding_rs` are supported, including Windows-1252 and Windows-1255. Labels
use WHATWG aliases (for example ISO-8859-1 maps to Windows-1252). Git's UTF-8 path
headers remain intact while file payloads and hunk function context are decoded.
Failed Git diagnostics preserve non-UTF-8 source bytes as a hexadecimal suffix,
so errors are readable without silently losing the original diagnostic data.
Legacy-encoding previews are labeled read-only for partial edits in both the UI
and core API. Whole-file staging and unstaging use Git directly without
application-side transcoding. Win32's diff context menu exposes the same
per-file temporary encoding overrides as egui (Default, UTF-8, Windows-1252,
Windows-1255, Shift_JIS, and ISO-8859-1); overrides affect previews only and
continue to disable partial edits.
Invalid sequences, unknown encodings, and non-ASCII-compatible encodings such as
UTF-16 or ISO-2022-JP report errors rather than guessing or substituting
replacement characters. Partial patches still require lossless UTF-8.
Commit diff content and blame still require UTF-8 (or a UTF-8-emitting textconv
converter); per-file charset decoding currently applies only to file diffs.
There is no system-locale guessing yet.
Commit metadata is requested from Git as UTF-8 independently of file content.

The diff pane supports **Stage Hunk**, **Stage Line**, **Unstage Hunk**,
**Unstage Line**, and confirmed **Revert Line**, **Revert Lines**, and **Revert
Hunk** actions. The Win32 **Commit > Side-by-Side Diff** toggle (also available
from the diff context menu) pairs old and new lines on one row while retaining
the original unified patch for navigation and partial operations. The choice is
saved in the Win32 session; binary previews remain unified.
These partial actions also work for untracked text files: stage selected lines
while leaving the rest unstaged, or unstage lines again without removing the
working file. An untracked file is a single addition hunk, so staging that hunk
stages the whole file. Reverting that hunk empties the untracked file without
deleting or staging it. A multi-line revert validates every selected line before
changing the worktree and rolls the whole operation back if applying one line
fails. A hunk revert refuses stale previews and leaves the index and other hunks
unchanged. Hunk stage and unstage also reject a preview changed since it was
selected before touching the index. Binary files do not support partial
operations. Partial actions use
the selected diff context and whitespace options; when whitespace is ignored,
whitespace-only changes are excluded from the available line and hunk actions.
Win32 follows the original dynamic wording (`For Commit` / `From Commit`) and
only enables hunk or line actions when the caret or selection actually targets
that kind of change. Multi-line staging and unstaging are prepared and validated
against one displayed diff, then applied to a temporary index and committed as
one all-or-nothing index update through `git update-index --index-info`, so Git's
own index lock protects the final commit and concurrent index changes are
rejected. Temporary index files use process/time/sequence uniqueness and are
removed automatically on every return path.
Unstaging a staged rename resets both paths in the index while keeping the
worktree rename.
Submodule diffs show Git's commit summaries instead of treating Git links as text
files. Stage or unstage a submodule as a whole; partial staging and revert
operations are disabled and also rejected by the core API. **Open Submodule**
opens an initialized submodule in its own repository tab, reusing an existing
tab and preserving the parent draft and nested changes. Win32 exposes this
from the Repository menu and a selected submodule's file context menu. An uninitialized
submodule reports an error instead of accidentally reopening its parent;
opening never initializes or fetches a submodule.
Binary file diffs likewise keep whole-file stage, unstage, discard, and revert
available while disabling hunk and line operations with an explicit status
explanation: “Binary diff preview supports whole-file operations only.”
Textconv and non-UTF-8 legacy-encoding previews follow the same
whole-file-only rule in Win32.
The file lists also show a **+ / −** control next to gitlinks. Expanding loads
the nested repository's local file statuses under the parent row without
changing selection, staging, or opening a tab. Collapse removes the nested
rows immediately; failures are reported in the parent status area. Win32 uses
the selected submodule's context menu to expand or collapse the same read-only
nested rows; selecting or double-clicking a nested row never stages, unstages,
or opens it as a parent-repository file. Nested rows use a lighter read-only
background and remain separately announced by native accessibility text.
When Windows High Contrast is enabled, the file lists and section headers use
the current system window, highlight, and text colors; theme changes repaint the
window immediately.
Win32 supports extended file selection with `Ctrl+Click` and `Shift+Click`.
Stage, Unstage, and Discard apply to every selected top-level file while nested
submodule rows remain read-only. The diff preview continues to follow the
focused item in the selection.
For submodule conflicts, **Use Ours**/**Use Theirs** records that side's exact
commit in the parent index without moving the nested checkout or changing local
edits. Choosing a deleted side removes only the index entry, not the nested
directory. The nested checkout may still differ from the selected commit.
**Mark Resolved** instead stages the submodule's current `HEAD`. File-oriented
merge tools and base-file preview are disabled for submodule conflicts;
mixed file/submodule type conflicts require manual Git resolution.
After a successful **Revert Line**, **Revert Lines**, or **Revert Hunk**, **Undo
Last Revert** appears beside the line actions, even if the working tree is now
clean. Each tab remembers only its most recent successful revert for the current
app session. Undo runs on the Git worker and does not change the index or commit
draft. It restores a multi-line selection as one transaction and refuses to
apply if the target file's contents, type, or permissions changed since the
revert, keeping the undo available after a failure. A successful undo consumes
it.
Commit messages retain lines beginning with Git's comment character. Trailing
spaces and tabs are removed per line, and repeated blank lines are compressed
before committing. **Sign Off** appends the configured Git committer identity as
a `Signed-off-by` trailer, avoids duplicating an existing final trailer, and
preserves Git message headers such as `Change-Id` directly above it.
The native commit editor reserves nine font-derived text lines, matching the
Tcl fork, while the five primary action buttons remain packed at the top of the
bottom-left action column.
**Check Spelling** runs Aspell asynchronously against the current commit draft.
It remains available from the Commit menu; the bottom action column matches
Tcl with Rescan, Stage Changed, Sign Off, Commit, and Push.
It reads the repository's `gui.spellingdictionary` setting, checks UTF-8 text,
and omits sign-off trailers. Misspellings and up to five suggestions are shown
in a separate window; applying a suggestion replaces only the reported word and
keeps the rest of the draft. The result is discarded if the draft has changed,
and the user can rerun the check. Install Aspell and configure a dictionary, for
example `git config gui.spellingdictionary en_US`; set the value to `none` to
disable spelling checks. The Options dialog edits both the global dictionary
and the active repository's override. A blank global setting uses Aspell's
default; a blank repository setting removes the local override and inherits
global configuration. Without Aspell, the launch error is reported in the
repository status. The native Win32 frontend exposes the same action beside
**Sign Off** and in the Commit menu, with a native list of issue/suggestion
rows. Win32 also renders lines beginning with the effective
`core.commentstring`/`core.commentchar` prefix in gray in the commit editor
without changing the message text.
**Amend Last Commit** loads the previous commit's message on the Git worker.
Its Staged Changes pane is rescanned against the previous commit's parent, so
the files included in that commit remain visible and their cached diffs use the
same amend base. An amended initial commit uses Git's current object-format
empty tree, so its original files also appear as staged. The commit-message
label identifies initial, normal, and merge commits, and shows the previous
commit's original author plus timezone-aware author date, matching the fork.
This is presentation-only; entering Amend does not rewrite the index or
repository.
Unchecking it restores the new-commit draft you had before entering amend mode.
Before restoring, the app reruns `prepare-commit-msg` against that saved draft;
a hook replacement becomes the restored message, while an absent or unchanged
hook leaves the saved draft intact.
Preparing amend is rejected when the repository has no commits or during a
merge, without replacing the draft. A successful commit clears the saved draft;
entering a merge exits amend mode and restores the new-commit draft.
The native Win32 frontend now uses this same per-tab saved-draft and worker
behavior rather than replacing only an empty editor synchronously. Failed Amend
entry rolls back the checkbox and saved-state marker; entering a merge restores
the normal draft and exits Amend for that repository tab. Temporary hook message
files are removed after hook success or failure.

Keyboard shortcuts follow the Git GUI bindings: **Ctrl+Enter** commits,
**Ctrl+S** adds a sign-off,
**Ctrl+T** stages or unstages the selected file, **Ctrl+R** or **F5** rescans
the active repository, and **Shift+F5** rescans all open tabs.
The native Win32 frontend also accepts the Tcl bindings from child controls:
**Ctrl+E** toggles amend, **Ctrl+I** stages changed files, **Ctrl+U**
unstages, **Ctrl+O** opens Checkout, **Ctrl+M** starts a local merge,
**Ctrl+P** opens Push, **Ctrl+J** reverts the selection, **Ctrl+Z/Ctrl+Y**
undo/redo the focused edit, **Ctrl+-/Ctrl+=** decrease/increase diff context,
and **F3/Shift+F3** navigate diff changes. **Ctrl+F** searches the diff.
Upstream git-gui's **Alt+1..4** bindings focus Unstaged, Staged, Diff, and Commit
Message respectively.
All native modal prompts consistently close on **Escape**, matching the normal
cancel path.
The Win32 diff context menu also includes the original common commands:
**Refresh**, **Copy**, **Select All**, and **Copy All**; Copy All restores the
prior caret/selection.
**Ctrl+S** or **Sign Off** appends the configured committer identity without
duplicating the final trailer. The Commit menu and diff context menu expose
the same rescan, context, whole-file, search, and change-navigation actions;
Always Show Entire File is a checked transient display option. In Win32's
single-window model, **Rescan All Tabs** scans the active repository first and
then queues the remaining tabs on the background worker; stale-result handling
is applied to both active and inactive repositories without blocking the UI.
**Help > Online Documentation** opens Git's installed web documentation for
`git-gui`.
Native rescans retain the selected file and restore the diff text selection and
scroll position when that file remains visible.

The native Win32 frontend now also provides selectable remote **Fetch**,
**Pull** and **Push** operations, an explicit **Prune** choice initialized from
`gui.pruneduringfetch`, push upstream/force-with-lease choices, ahead/behind or
gone-upstream status, operation cancellation, and Add/Remove Remote dialogs.
Pull and Push are blocked during merges, Push is blocked during Amend, and
cancelled network operations trigger a refresh before retrying. Force-with-lease
pushes fetch their configured remote immediately before pushing so the lease is
fresh; arbitrary push destinations retain Git's lease behavior without a fetch.
Pull requires a usable configured upstream; Win32 disables it when the upstream
ref is gone, and the core rejects missing/gone upstreams before starting Git.
Local tags can be lightweight,
annotated, or signed: **Create Tag** asks for a target and annotation message,
and signed tags require a nonempty message and use Git's configured key without
falling back to an unsigned tag. Remote tag push/deletion remains explicit and
non-forcing.

The native Branch selector lists local branches followed by cached
remote-tracking branches, labeled `[tracking] origin/name`. **Switch Branch**
checks out a tracking tip at detached `HEAD`, matching Tcl's remote-tracking
checkout behavior without creating or moving a local branch. Local switching,
tracking checkout, create, merge and delete all run on the native Git worker;
local Delete remains disabled for tracking refs. Tracking checkout is
validated to reject arbitrary refs and `remote/.../HEAD` aliases.
**Branch > Checkout...** provides Tcl's typed revision hierarchy in a native
dialog: Local Branch, Tracking Branch, Tag and Revision Expression. Local
selection attaches HEAD to the chosen branch; tracking, tag and expression
selection use a validated detached checkout. The displayed tracking/tag name is
separate from the full Git ref used for checkout.

**Remote > Delete Branch...** lists the selected remote's cached tracking branches with
extended selection. It defaults to **Delete only if merged into** the selected
local branch; unchecking that option is an explicit always-delete override.
Git verifies every selected branch against the chosen local branch before the
push. A second confirmation names the remote, branches, and policy, and the
deletion runs on the cancellable worker. Fetch first when the tracking refs are
stale.

**Push...** opens a Tcl-style multi-branch transfer dialog. Select any local
branches, choose a configured remote or type an arbitrary URL/path, and
optionally include tags or use thin packs. Force-with-lease is the explicit
rewrite mode and receives a separate fetch-first warning; unconditional force
is not supported. Git operations run on the cancellable worker.

Configured Git GUI tools can run from the tool selector, honoring file
requirements and confirmation. Tools with `argprompt` or `revprompt` receive
native argument/revision input instead of being disabled. Revision input is an
editable combo box populated with local branches, remote-tracking branches, and
tags; direct revision expressions such as `HEAD~2` remain valid. The checkout
picker enriches every branch and tag row with its subject, author, date, and
abbreviated object ID while retaining the exact underlying ref for checkout.
Tools with
`revunmerged` list only revisions not merged into the current `HEAD`. The diff toolbar
supports hunk/line staging and unstaging, selected multi-line staging and
unstaging, hunk or selected-line revert, and one transactional Undo Revert.
The **Tools** menu rebuilds on rescan. It groups effective definitions under
Repository, Global, or System, nests tool names at `/` separators, expands
`@BASE@` in displayed labels, and launches entries through the same worker and
prompt/confirmation path as **Run Tool**. A local definition shadows a global or
system definition of the same name. Menu entries gray out while a worker runs
or when a file-requiring tool has no selected file.
**Tools > Add...** creates repository-local or global `guitool.*` configuration with
confirmation, file requirement, silent execution, no-rescan, argument-prompt,
and revision-prompt flags. **Tools > Remove...** protects system-defined tools and confirms
before deleting local/global sections. Tools or commands containing `@BASE@`
show and execute the configured base branch; tools requiring a base are hidden
when no configured candidate exists.
**Repository > Blame Selected File** uses the selected tracked file, and Explore, Git Bash, and
current/all history launchers in the Repository menu run in the repository without blocking the UI.
Network, branch, tag, configured-tool, conflict and repository-maintenance
operations run off the native UI thread. Whole-file staging/unstaging, partial
hunk/line staging and unstaging, hunk/range revert, Undo Revert, worktree
discard, Commit/Amend, local/remote tag and remote/tool/configuration changes,
Abort Merge and Options saves also run on that worker. Controls that mutate the
repository disable while the worker is active; user confirmation, dialog input
and the diff selection are still captured on the UI thread before work begins.

During a merge, Win32 loads Git's prepared merge message when the draft is
empty. Selecting an unresolved file exposes **Use Ours**, **Use Theirs**,
**Mark Resolved**, **Show Base**, and **Open Merge Tool** controls. Ours/Theirs
requires confirmation and uses the shared side-resolution logic, including
deletion, symlink checkout, and index-only submodule handling. Mark Resolved refuses a working
file that still contains conflict markers. Base preview is read-only and
reports missing, binary, or unsupported base forms. Partial hunk/line and
discard actions are disabled for unresolved paths. Merge-tool launch is
confirmed, requires an effective GUI merge tool, and warns that Git may stage
the result. Side resolution, marker checks, base reads, and merge-tool execution
run on the Win32 Git worker. When exactly one conflict exists, controls remain usable even if
the native accessibility layer does not deliver a list selection notification.

**Edit > Options...** edits repository-local fetch pruning, trust-mtime rescans,
detached-HEAD commit warnings, whole-file diffs, and diff context. The native
rescan and diff/partial-edit paths now honor those saved values. The same
dialog additionally edits untracked-file display, file-list autosizing,
textconv, repository-local user name/email, GUI merge tool, and `gui.diffopts`
(blank fields remove local overrides), browser command, new-branch template,
spelling dictionary, commit-message width, and merge summary/verbosity/diffstat.
Detached
commits require confirmation only when the effective warning setting is
enabled.

Compared with the Tcl and egui frontends, the native Win32 frontend still uses
a flat editable revision picker instead of the exact hierarchical Tcl revision
tree, and its Options dialog uses compact native controls rather than the Tcl
layout. These differences are presentation-level: the practical configured
revision and repository-setting surfaces are available. Check **Edit global
defaults (all repositories)** in Options to load and save the same settings in
the user's global Git configuration; repository-local overrides still take
precedence, and invalid numeric values are rejected rather than silently
replaced. The **Global fonts** fields edit the main and diff/console font family
and size; like Tcl, fonts are always saved globally. Saving re-applies them to
the open window immediately; empty families and sizes outside 6–72 are rejected.

**Repository > Browse Branch Files...** opens a native committed/working-tree
browser. The committed view accepts a branch, tag, or commit and previews the
pinned blob without touching the worktree. Initialized submodules are expanded
inline to the exact commit pinned by that snapshot; the gitlink row remains
visible and nested blobs, blame, and commit actions use the submodule's own
repository object database. The working-tree view includes tracked and
non-ignored untracked regular files plus initialized submodule contents,
recursing safely through nested submodules while omitting unavailable
worktrees. Both support path filtering, explicit **Show Contents**, and
binary/non-UTF-8 size notices. Selecting a submodule shows its nested status;
**Open Submodule** switches the browser into that initialized repository.
Committed files can be blamed;
the native blame toolbar adds **Parent Blame**, **History**, and **Commit
Detail**. The detail view shows the attributed commit's full metadata, message
and patch; **Blame** reloads the pinned attribution view afterward. Nearby
history marks the attributed commit. File-list loading, content reads, blame,
nearby history, commit detail, submodule status and Open Submodule run on
stale-result-rejecting browser workers, so the native dialog remains responsive
during Git operations.

**Rescan All Tabs** refreshes every open repository in the background without
changing the active tab or commit drafts. Tabs already running a Git operation
queue one refresh after it completes; repeated requests are coalesced.
Inactive tabs also receive refreshed status, branch lists, and history.
Regaining focus after the application window was inactive automatically runs
the same all-tab refresh; the initial window focus does not add a redundant scan.

**Add Remote...** configures a named URL or local path without fetching;
it is available even when no remotes exist. **Remove Remote...** asks for
confirmation before removing the selected remote and its remote-tracking
branches. Local branches and files, and the remote server, are unchanged.
Both operations run on the tab's Git worker and refresh remote/upstream state.

**Browse Files...** has two read-only views. **Committed Snapshot** opens the
selected history commit or `HEAD` by default; enter another revision and click
**Load**. **Working Tree** lists existing regular files tracked by Git or
unignored and untracked; ignored files, symlinks, and submodule contents are
omitted. Both views support case-insensitive path filtering and file previews,
loaded on the tab's Git worker without changing the worktree or index.
Committed previews use the listed blob ID, so later branch movement cannot
change the displayed snapshot. Binary and non-UTF-8 files report their size
instead of showing corrupted text.
Select **Blame** above a file preview to show each line's number, commit,
author, commit summary and content in a fixed-column table. Long cells are
truncated to keep the columns readable; hover a cell to see its full text.
Attribution uses the loaded snapshot's full commit ID, even if the branch moves
afterwards; **Show Contents** returns to the plain preview. Blame is read-only
and available for UTF-8 committed-snapshot files without NUL bytes.
Click a commit ID in the blame table to open its full message, author metadata
and patch in a separate read-only window. It loads the attributed commit, not
the current branch tip, and preserves the blame view, worktree and commit draft.
The visible **History** column opens a **Blame History** window in app, listing
nearby commits from the configured `gui.blamehistoryctx` date radius and marking
the attributed commit. Select any nearby commit to inspect its full message and
patch, or use **Open in gitk** to retain the external history graph.
Right-click a blamed commit and choose **Blame Parent Commit** to inspect the
file before that line's attributed change. Navigation follows Git's recorded
parent and original filename across renames, and scrolls to the corresponding
parent line (or the nearest line for newly inserted text). The action is
disabled when the line has no earlier file version. **Back to Previous Blame**
restores earlier snapshots without rerunning Git or discarding the local draft.

Story details derive an Azure DevOps organization from a supported repository
remote when available, then fall back to the Azure CLI's validated configured
default. Azure CLI output accepts UTF-8 and Windows-1252. Details include
Description/Acceptance Criteria and the standard Repro Steps field used by
Bugs; the organization URL is restricted to Azure DevOps host/organization
characters before it is passed to `cmd.exe`.

For an unresolved regular-file conflict with both sides present, **Open Merge
Tool...** launches the configured Git `merge.guitool` after confirmation. The
tool may edit the working file and Git may stage its result; inspect the file
and index afterwards. Deletion, symlink, submodule, and mixed-type conflicts are
resolved through their dedicated Ours/Theirs/index flows rather than sent to an
external text merge tool. If no GUI merge tool is configured, the action reports
that instead of launching a terminal tool.
**Show Base Version** displays the read-only index stage 1 for the selected
conflict. Add/add conflicts have no base and report that explicitly; binary
base blobs show a size notice. Viewing the base does not alter the index or
working file.

**Tags...** lists local tags and creates lightweight, annotated, or signed
annotated tags at a branch, tag or commit ID (default `HEAD`). Existing tags
are never replaced. Annotated tags require a message; signed tags use Git's
configured signing key and report signer failures without creating an unsigned
tag. The signed-tag success path was verified in a disposable repository with
repository-local SSH signing configuration and the user's existing GitHub SSH
authentication key; `Repository::create_signed_tag` succeeded and Git verified
the signature against the matching public key. This was a core-level test, not
a live UI signing or GitHub “Verified” status check, and did not change the main
repository's signing configuration or history. The native Win32 signed-tag
dialog has been live-inspected, but signer invocation and GitHub status remain
separately unverified. **Delete Selected Tag...** asks
for confirmation; it only deletes the
local tag, not any remote copy.
Commits inherit Git's signing configuration without forcing `--no-gpg-sign`.
When `commit.gpgsign=true` and the configured signer fails, the commit aborts;
the implementation never falls back to creating an unsigned commit.
Same-named branches and tags remain separate; branch merges use the branch ref.
In the remote section, choose a configured remote and **Load Remote Tags**.
**Push Selected Local Tag...** and **Delete Selected Remote Tag...** both
require confirmation naming the tag and remote. Push never force-replaces an
existing tag; deleting a remote tag preserves local tags and all branches.
The remote list is invalidated after changes; reload it to see current tags.
Network operations can be cancelled, but cancellation cannot undo server changes.
Tag operations run on the tab's Git worker.

Fetch, fast-forward Pull, and confirmed Push run in the background. **Cancel**
stops the Git process and its helpers; the tab remains busy until they exit
and repository state is refreshed. On Windows, network commands start inside
a kill-on-close job so cancelling also terminates their helper processes
without opening a console window. Cancellation does not roll back changes
already made locally or on a remote. Verify both before retrying, especially
after cancelling Push. No lock files are automatically removed.
The Push confirmation can opt into **Force with lease**, which uses
`--force-with-lease` for non-fast-forward histories. It is off by default and
warns that fetch should be run first so unseen remote commits are protected.

### Live UI automation

Set `GIT_GUI_RUST_AUTOMATION_DIR` to a scratch directory to let a test driver
control `git-gui-rust-egui` without focusing it. The window opens without taking
focus, and the app replays `*.json` command files that appear in `<dir>/inbox`.
Write each file under a temporary name and rename it to `.json` when complete.
Each file holds one command object or an array of them:

```json
[{"type": "click", "x": 1064, "y": 953, "screen_pixels": true},
 {"type": "text", "text": "Subject"},
 {"type": "key", "key": "Enter", "ctrl": true}]
```

Commands are `key` (egui key name plus optional `ctrl`, `shift`, `alt`),
`text`, `paste`, `copy`, `cut`, `click` (window-local points, or physical
screen pixels with `screen_pixels`), and `window_focus`. Input is injected
directly into egui, so it does not depend on OS keyboard focus.
The Windows-only `screenshot` command, `{"type":"screenshot",
"name":"options-20261118.bmp"}`, saves the current top-level app window into
the automation directory for durable visual-history captures.
In automation mode, native window focus is ignored: the app sees the window
as focused until a `window_focus` command changes that. Regaining focus
therefore triggers a rescan only when a test asks for it.
The app writes `<dir>/state.json` with the number of processed commands,
errors, whether a widget has keyboard focus, and per-tab head, file counts,
commit message, status and refresh counts. It also reports rescan counts by
trigger: shortcut, shortcut-all, menu and window focus.
`rust/tools/egui-automation.ps1` wraps this protocol. Its
`Start-GitGuiAutomation` gives the app a private `APPDATA` so the saved tab
session is untouched, and `Invoke-GitGuiCommand` waits until commands are
replayed and Git work is idle. Leave the variable unset for normal use.

# Building and installing

You need to have the following dependencies installed before you begin:

- Git
- Tcl
- Tk
- wish
- Gitk (needed for browsing history)
- msgfmt

Most of Git GUI is written in Tcl, so there is no compilation involved. Still,
some things do need to be done (mostly some substitutions), so you do need to
"build" it.

You can build Git GUI using:

```
make
```

And then install it using:

```
make install
```

You probably need to have root/admin permissions to install.

# Contributing

The project is currently maintained by Johannes Sixt at
https://github.com/j6t/git-gui. Even though the project is hosted at
GitHub, the development does not happen over GitHub Issues and Pull Requests.
Instead, an email based workflow is used. The Git mailing list
[git@vger.kernel.org](mailto:git@vger.kernel.org) is where the patches are
discussed and reviewed.

More information about the Git mailing list and instructions to subscribe can
be found [here](https://git.wiki.kernel.org/index.php/GitCommunity).

## Sending your changes

Since the development happens over email, you need to send in your commits in
text format. Commits can be converted to emails via the two tools provided by
Git: `git-send-email` and `git-format-patch`.

You can use `git-format-patch` to generate patches in mbox format from your
commits that can then be sent via email. Let's say you are working on a branch
called 'foo' that was created on top of 'master'. You can run:

```
git format-patch -o output_dir master..foo
```

to convert all the extra commits in 'foo' into a set of patches saved in the
folder `output_dir`.

If you are sending multiple patches, it is recommended to include a cover
letter. A cover letter is an email explaining in brief what the series is
supposed to do. A cover letter template can be generated by passing
`--cover-letter` to `git-format-patch`.

After you send your patches, you might get a review suggesting some changes.
Make those changes, and re-send your patch(es) in reply to the first patch of
your initial version. Also please mention the version of the patch. This can be
done by passing `-v X` to `git-format-patch`, where 'X' is the version number
of the patch(es).

### Using git-send-email

You can use `git-send-email` to send patches generated via `git-format-patch`.
While you can directly send patches via `git-send-email`, it is recommended
that you first use `git-format-patch` to generate the emails, audit them, and
then send them via `git-send-email`.

A pretty good guide to configuring and using `git-send-email` can be found
[here](https://www.freedesktop.org/wiki/Software/PulseAudio/HowToUseGitSendEmail/).

### Using your email client

If your email client supports sending mbox format emails, you can use
`git-format-patch` to get an mbox file for each commit, and then send them. If
there is more than one patch in the series, then all patches after the first
patch (or the cover letter) need to be sent as replies to the first.
`git-send-email` does this by default.

### Using GitGitGadget

Since some people prefer a GitHub pull request based workflow, they can use
[GitGitGadget](https://gitgitgadget.github.io/) to send in patches. The tool
was originally written for sending patches to the Git project, but it now also
supports sending patches for git-gui.

Instructions for using GitGitGadget to send git-gui patches, courtesy of
Johannes Schindelin:

If you don't already have a fork of the [git/git](https://github.com/git/git)
repo, you need to make one. Then clone your fork:

```
git clone https://github.com/<your-username>/git
```

Then add GitGitGadget as a remote:

```
git remote add gitgitgadget https://github.com/gitgitgadget/git
```

Then fetch the git-gui branch:

```
git fetch gitgitgadget git-gui/master
```

Then create a new branch based on git-gui/master:

```
git checkout -b <your-branch-name> git-gui/master
```

Make whatever commits you need to, push them to your fork, and then head over
to https://github.com/gitgitgadget/git/pulls and open a Pull Request targeting
git-gui/master.

GitGitGadget will welcome you with a (hopefully) helpful message.

## Signing off

You need to sign off your commits before sending them to the list. You can do
that by passing the `-s` option to `git-commit`. You can also use the "Sign
Off" option in Git GUI.

A sign-off is a simple 'Signed-off-by: A U Thor \<author@example.com\>' line at
the end of the commit message, after your explanation of the commit.

A sign-off means that you are legally allowed to send the code, and it serves
as a certificate of origin. More information can be found at
[developercertificate.org](https://developercertificate.org/).

## Responding to review comments

It is quite likely your patches will get review comments. Those comments are
sent on the Git mailing list as replies to your patch, and you will usually be
Cc'ed in those replies.

You are expected to respond by either explaining your code further to convince
the reviewer what you are doing is correct, or acknowledge the comments and
re-send the patches with those comments addressed.

Some tips for those not familiar with communication on a mailing list:

- Use only plain text emails. No HTML at all.
- Wrap lines at around 75 characters.
- Do not send attachments. If you do need to send some files, consider using a
  hosting service, and paste the link in your email.
- Do not [top post](http://www.idallen.com/topposting.html).
- Always "reply all". Keep all correspondents and the list in Cc. If you reply
  directly to a reviewer, and not Cc the list, other people would not be able
  to chime in.
