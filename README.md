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

## File-list autosizing

The Unstaged and Staged file lists automatically share the left column
according to their contents. The column fits the longest displayed path,
with a minimum width of 300 pixels or 20% of the available window width,
whichever is larger, and a maximum of 40%. In narrow windows, the 40%
maximum takes precedence so the diff area retains its space.

Dragging a divider pins its position for that repository tab for the
session; double-clicking it resumes autosizing. Disable **Autosize file
lists** in Options (`gui.autosizefilelists`) to use fixed dividers.

The status bar shows a native progress indicator only while operations are
active; no empty indicator is displayed when idle.

## Repository tabs

Use **Tabs** at the right of the tab strip to choose one grouping mode:

- **Repository** (the default): group a repository and its linked worktrees.
- **Story**: group tabs across repositories by their story number. Branches
  starting with `t/`, `story/`, `bug/`, or `task/`, followed by a positive
  number and either `-`, `_`, `/`, or the end of the name, are recognized.
  For example, `t/191750-fix` belongs to story 191750; arbitrary numbers in
  release or feature branch names are not treated as stories.
- **None**: show individual tabs without group colors or collapse controls.

The separate **+** (expand all) and **-** (collapse all) buttons beside
**Tabs** apply only to the current grouping mode. Both are disabled in
**None** mode. Click a group's colored +/- icon to expand or collapse
just that group. A collapsed story shows its number and the number of hidden
tabs; expanded story tabs also identify their repository. Tabs without a
story remain individually visible at the end of the story view.

Right-click a tab for **Worktrees** or **Story assignment...**, or select a
tab and press Shift+F10 or the Menu key to open the same menu under that tab.
The **Worktrees** submenu lists the main repository and each linked worktree
with its branch and any locked/prunable state, checks the clicked tab's
worktree, and opens the chosen one in a new tab or switches to the tab that
already shows it. Bare, prunable and missing entries are disabled;
**Manage Worktrees...** opens the full worktree list. A story
assignment applies to that worktree, overriding branch detection; save a
blank number to return to automatic detection. Detached HEAD tabs have no
automatic story. Assignments are saved globally by worktree path
(`gui.tabstory`); the selected grouping mode is saved as `gui.tabgrouping`.
Branch changes are reflected on rescan, and switching modes rereads all tabs'
branches without changing the active repository context.

The repository path, current branch and story share a compact header row. Click the
repository path to open that folder, or right-click it for **Open Folder** and
**Copy Path**. Hover over either field to see its full value. For linked
worktrees, the path is the main repository folder shown in the header.
When the branch has an upstream, the header shows how many commits it is
ahead (↑) or behind (↓), or that the upstream is gone; hovering over the
branch explains the counts. They come from local remote-tracking branches
and refresh on rescan and after fetch, prune or pull.

### Recent and pinned repositories

**Repository > Open Recent In New Tab** lists pinned repositories first, with
a checkmark, followed by the most recent ones (up to `gui.maxrecentrepo`).
Choosing an entry switches to its tab if it is already open. Use
**Pin Current Repository** / **Unpin Current Repository** in that submenu,
or **Pin / Unpin Repositories...** to check several repositories at once and
order them with **Move Up** and **Move Down** before saving. Pins are stored
in global `gui.pinnedrepo` entries, independently of the recent-history
limit, and up to 100 repositories can be pinned.

Switching modes preserves the active tab. Each mode remembers its tab order
and collapsed groups for the current application session; switching back
restores that view. In **None** mode, drag tabs to arrange them freely.

### ADO story information

For tabs with a story number, the tooltip shows the story title and a short
description preview. The header shows the title inside the tab in every
grouping mode. Click the title to open its ADO card,
**Details** to expand the description and acceptance criteria, or **Refresh**
to fetch updated information. Hover over the title to see its full text and
what clicking it does. Details omit blank lines to use less space; the cached
story text is unchanged. Tab labels remain short.

Hover over the tab controls, story buttons, diff path or change map, and
**Stage Changed** for a short explanation of their actions. Hover over a
diff hunk header (`@@ -10,4 +10,5 @@`) to see which original and updated
lines it covers, in plain language.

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

## Remote operations

**Remote > Pull (Fast-Forward Only)** runs `git pull --ff-only` for the
current branch's configured upstream. It never merges or rebases: a branch
that has diverged is left unchanged and the console reports why. Pull is
unavailable on a detached HEAD, during a merge, in Amend mode, or when the
branch has no upstream or the upstream is gone. The repository is rescanned
afterwards.

**Push...** offers **Force with lease** (`--force-with-lease`) next to the
plain force option; only one can be selected. With a lease, Git overwrites
a remote branch only if it still matches your last fetch, so commits pushed
by someone else since then are not discarded. Git GUI does not fetch before
a lease push, because that would make the lease meaningless.

**Remote > Tags...** lists local tags, and **Load Remote Tags** lists the
selected remote's tags. **Push Selected Local Tag...** and
**Delete Selected Remote Tag...** both ask for confirmation naming the tag
and remote. A push never replaces an existing remote tag, and deleting a
remote tag keeps local tags and all branches. The remote list is cleared
after either change; load it again to see the current tags.

### Tab grouping tests

Run `tclsh t/tab-grouping.tcl` with Tk available and Git's runtime commands
on `PATH` (on Windows, the same Git `usr/bin` and `ucrt64/bin` directories
used by `run.bat`). The tests use temporary repositories and an isolated
global Git configuration, including a full application startup and tab
context-switching check that also covers the worktree submenu, pinned
repositories, hunk-header explanations, upstream status, fast-forward pull,
force-with-lease and remote tags. They require a graphical session.

Run `tclsh t/story-details.tcl` for asynchronous metadata/UI tests with fake
responses, and `powershell -NoProfile -File t/story-details.ps1` on Windows
for isolated helper tests using a fake Azure CLI, including an actual desktop
Wish launch (Git's `wish.exe` must be on `PATH`). These do not contact ADO.
To explicitly validate the real CLI connection and UI metadata flow, run
`tclsh t/story-details.tcl --live <work-item-id>` with an accessible work item.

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
