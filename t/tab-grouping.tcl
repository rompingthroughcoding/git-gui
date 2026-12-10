# Copilot session: fe191e83-fcaf-45a1-aee2-865fe2592e65; title: Story tab grouping
# Run with tclsh on a system with Tk and Git installed.
package require Tk
wm withdraw .

set checks 0
set story_test_worker [file normalize [file join [file dirname [info script]] story-details.tcl]]
proc check {condition message} {
	if {![uplevel 1 [list expr $condition]]} { error $message }
	incr ::checks
}

if {[lindex $argv 0] eq "--startup"} {
	proc bgerror {message} { puts stderr $::errorInfo; exit 1 }
	proc error_popup {message} { puts stderr $message; exit 1 }
	after 90000 { puts stderr "Timed out waiting for full application startup"; exit 1 }
	set startup_path [lindex $argv 1]
	set argv0 [file normalize [file join [file dirname [info script]] .. git-gui.sh]]
	set argv {}
	source $argv0
	rename ado_story_command real_ado_story_command
	proc ado_story_command {key} {
		return [list [info nameofexecutable] $::story_test_worker --worker [lindex $key 1]]
	}
	proc verify_startup {} {
		if {$::rescan_active > 0 || [array size ::repo_tab_pending] > 0} {
			after 100 verify_startup
			return
		}
		if {$::ado_story_channel ne {} || [llength $::ado_story_queue] > 0} {
			after 100 verify_startup
			return
		}
		check {$::repo_tab_grouping eq "story"} {Startup restores story grouping}
		check {[llength [.repotabs tabs]] == 4} {Startup restores all repository tabs}
		set selected [.repotabs select]
		set ::startup_tab $selected
		check {$::tab_path($selected) eq $::startup_path} {Startup restores active tab}
		check {[repo_tab_story $selected] eq "191750"} {Startup restores manual assignment}
		check {[$selected.story.title cget -text] eq "Story: 191750 - Example story 191750"} {Full application shows fetched story title}
		check {[string match {*Acceptance criteria*} [$selected.story_details.text get 1.0 end]]} {Full application includes description and acceptance criteria}
		check {[repoctx::current] eq $::tab_ctx($selected)} {Selected context matches active tab}
		check {[regexp {dropdown|arrow|indicator} [ttk::style layout TMenubutton]]} {Native Tabs control has dropdown arrow}
		wm geometry . 1000x700
		update
		check {[winfo rooty $selected.repository] == [winfo rooty $selected.branch]} {Repository and branch share one row}
		check {[dict get [grid info $selected.story] -row] == 0 &&
			[dict get [grid info $selected.story] -in] eq "${selected}.header"} {Story shares the compact header}
		check {[winfo rootx $selected.repository] < [winfo rootx $selected.branch] &&
			[winfo rootx $selected.branch] < [winfo rootx $selected.story]} {Header order is repository, branch, story}
		check {[winfo rootx $selected.branch] < [winfo rootx $selected.header] +
			[winfo width $selected.header] / 3} {Branch starts in the left third of the header}
		check {[winfo width $selected.repository] > 0 && [winfo width $selected.branch] > 0} {Both header fields remain visible}
		event generate $selected.story.title <Enter>
		set tooltip_command [lindex [after info $::repo_tab_hover_timer] 0]
		uplevel #0 $tooltip_command
		check {[string match {*Example story 191750*Click to open*this work item in Azure DevOps*} \
			[.repo_tab_tooltip.text cget -text]]} {Story hover explains the link and shows the full title}
		event generate $selected.story.title <Leave>
		check {![winfo ismapped .repo_tab_tooltip]} {Leaving the story hides its tooltip}
		set story_key [ado_story_key $selected]
		set saved_story $::ado_story_cache($story_key)
		set ::ado_story_cache($story_key) [dict create state loading]
		ado_story_show_title_tooltip $selected
		check {![string match {*Click to open*} [.repo_tab_tooltip.text cget -text]]} {Loading story does not promise a working link}
		set ::ado_story_cache($story_key) $saved_story
		repo_tab_hide_tooltip
		foreach {widget expected} [list \
			.tab_controls {*grouped*repository*story*} \
			$selected.story.details {*description*acceptance criteria*} \
			$selected.story.refresh {*updated story information*} \
			$selected.vpane.lower.commarea.buttons.incall {*Untracked files*settings*} \
			$selected.vpane.lower.diff.body.map {*navigate the diff*}] {
			uplevel #0 [bind $widget <Enter>]
			set tooltip_command [lindex [after info $::repo_tab_hover_timer] 0]
			check {[string match $expected [lindex $tooltip_command 1]]} "Tooltip explains $widget"
			repo_tab_hide_tooltip
		}
		set saved_diff_path $::current_diff_path
		trace remove variable ::current_diff_path write trace_current_diff_path
		set ::current_diff_path {}
		diff_path_tooltip
		check {$::repo_tab_hover_timer eq {}} {Empty diff path has no open tooltip}
		set ::current_diff_path "test-file"
		uplevel #0 [bind $selected.vpane.lower.diff.header.path <Enter>]
		set tooltip_command [lindex [after info $::repo_tab_hover_timer] 0]
		check {[string match {*open the file*right-click*} [lindex $tooltip_command 1]]} {Diff path tooltip explains its actions}
		repo_tab_hide_tooltip
		set ::current_diff_path $saved_diff_path
		trace add variable ::current_diff_path write trace_current_diff_path
		set saved_branch $::current_branch
		set ::current_branch "long-test-branch"
		repo_header_branch_tooltip
		set tooltip_command [lindex [after info $::repo_tab_hover_timer] 0]
		check {[string first $::current_branch [lindex $tooltip_command 1]] >= 0} {Hover schedules the full branch tooltip}
		repo_tab_hide_tooltip
		set ::current_branch $saved_branch
		set expected_path [file nativename [dict get $::repo_tab_family($selected) repository]]
		$selected.repository_menu invoke 1
		check {[clipboard get] eq $expected_path} {Copy Path copies the displayed main repository folder}
		rename safe_exec_bg real_safe_exec_bg
		proc safe_exec_bg {command} { set ::header_open_command $command }
		$selected.repository_menu invoke 0
		check {[lindex $::header_open_command end] eq $expected_path} {Open Folder opens the displayed repository folder}
		event generate $selected.repository <Button-1>
		check {[lindex $::header_open_command end] eq $expected_path} {Click opens the displayed repository folder}
		rename safe_exec_bg {}
		proc safe_exec_bg {command} { error "test open failure" }
		rename error_popup real_error_popup
		proc error_popup {message} { set ::header_error $message }
		$selected.repository_menu invoke 0
		check {[string match {*test open failure*} $::header_error]} {Open failure is reported}
		rename error_popup {}
		rename real_error_popup error_popup
		rename safe_exec_bg {}
		rename real_safe_exec_bg safe_exec_bg
		set other_tab {}
		foreach tab [.repotabs tabs] {
			if {[repo_header_path $tab] ne $expected_path} { set other_tab $tab; break }
		}
		check {$other_tab ne {}} {A second repository is available}
		$other_tab.repository_menu invoke 1
		check {[clipboard get] eq [repo_header_path $other_tab]} {Copy Path uses its tab even when another is selected}
		foreach {left right} {.tab_controls .group_expand .group_expand .group_collapse .group_collapse .rescan_all} {
			check {[winfo rootx $left] + [winfo width $left] <
				[winfo rootx $right]} {Tab-strip controls do not overlap}
		}
		set margin [lindex [ttk::style lookup Repo.TNotebook -tabmargins] 2]
		check {$margin >= [winfo width .tab_controls] + [winfo width .group_expand] +
			[winfo width .group_collapse] + [winfo width .rescan_all]} {Tab strip reserves all controls}
		repo_tab_set_all 1
		update
		repo_tab_set_grouping repository
		update
		check {[.repotabs select] eq $selected && [repoctx::current] eq $::tab_ctx($selected)} {Live grouping switch preserves context}
		repo_tab_set_grouping story
		repo_tab_set_all 0
		update
		set target {}
		foreach tab [.repotabs tabs] {
			if {$tab ne $selected && [repo_tab_story $tab] eq "191750"} { set target $tab }
		}
		check {$target ne {}} {Cross-repository story target exists}
		.repotabs select $target
		update
		check {[repoctx::current] eq $::tab_ctx($target)} {Tab selection switches real context}
		$target.repository_menu invoke 1
		check {[clipboard get] eq [file nativename [dict get $::repo_tab_family($target) repository]]} {Copy Path follows the clicked tab}
		repo_tab_show_tooltip $target
		check {[string match {*Story: 191750*} [.repo_tab_tooltip.text cget -text]]} {Tooltip names active story group}
		check {[string match {*Right-click a tab for worktrees and story assignment*} [.repo_tab_tooltip.text cget -text]]} {Tab tooltip explains the context menu}
		repo_tab_hide_tooltip
		set clicked [lindex [.repotabs tabs] [.repotabs index @20,10]]
		rename tk_popup real_tk_popup
		proc tk_popup {menu x y args} { set ::popup_at [list $menu $x $y] }
		repo_tab_right_click 20 10
		check {[.repo_tab_menu type 0] eq "cascade" &&
			[.repo_tab_menu entrycget 0 -menu] eq ".repo_tab_menu.worktrees"} {Context menu has a Worktrees submenu}
		check {[.repo_tab_menu entrycget 1 -command] eq [list repo_tab_assign_story $clicked]} {Context menu assigns story to clicked tab}
		set wt_menu .repo_tab_menu.worktrees
		set wt_rows [repo_tab_worktree_rows $::tab_path($clicked)]
		check {[llength $wt_rows] >= 1 && [$wt_menu index end] == [llength $wt_rows] + 1} {Worktree submenu lists every worktree}
		check {[$wt_menu type 0] eq "radiobutton" && [string match {*(main)*} [$wt_menu entrycget 0 -label]]} {Main repository is first in the submenu}
		check {[$wt_menu entrycget end -command] eq [list repo_tab_list_worktrees $clicked]} {Submenu links to Manage Worktrees}
		check {[$wt_menu type [expr {[$wt_menu index end] - 1}]] eq "separator"} {Manage Worktrees is separated from the list}
		set checked {}
		for {set i 0} {$i < [llength $wt_rows]} {incr i} {
			if {[$wt_menu entrycget $i -value] eq $::repo_tab_menu_worktree} { lappend checked $i }
		}
		check {[llength $checked] == 1 &&
			[string equal -nocase [$wt_menu entrycget [lindex $checked 0] -value] $::tab_path($clicked)]} {Clicked tab's worktree is checked}
		check {[lindex [$wt_menu entrycget [lindex $checked 0] -command] 0] eq "repo_open_or_select"} {Choosing a worktree opens or switches to its tab}
		set before_tabs [llength [.repotabs tabs]]
		$wt_menu invoke [lindex $checked 0]
		check {[llength [.repotabs tabs]] == $before_tabs && [.repotabs select] eq $clicked} {Choosing an open worktree switches tabs without duplicating it}
		set missing_dir [file join [file dirname $::startup_path] removed-worktree]
		set saved_git_env [list $::env(GIT_DIR) $::env(GIT_WORK_TREE)]
		unset ::env(GIT_DIR) ::env(GIT_WORK_TREE)
		exec git -C $::startup_path worktree add -q -b removed $missing_dir 2>@1
		lassign $saved_git_env ::env(GIT_DIR) ::env(GIT_WORK_TREE)
		file delete -force $missing_dir
		repo_tab_popup_menu $::startup_tab 0 0
		set wt_labels {}
		for {set i 0} {$i <= [$wt_menu index end]} {incr i} {
			if {[$wt_menu type $i] ne "separator"} { lappend wt_labels [$wt_menu entrycget $i -label] }
		}
		check {[$wt_menu index end] == 5} "Startup repository lists main, two worktrees and the removed one: $wt_labels"
		set disabled 0
		for {set i 0} {$i <= [$wt_menu index end]} {incr i} {
			if {[$wt_menu type $i] eq "radiobutton" && [string match *removed-worktree* [$wt_menu entrycget $i -label]]} {
				set disabled [expr {[$wt_menu entrycget $i -state] eq "disabled"}]
			}
		}
		check {$disabled} {Missing or prunable worktrees are disabled}
		exec git -C $::startup_path worktree prune
		check {[bind .repotabs <Shift-F10>] ne {}} {Shift+F10 is bound on the tab strip}
		set ::popup_at {}
		set selected_now [.repotabs select]
		repo_tab_menu_key
		lassign $::popup_at popup_menu popup_x popup_y
		check {$popup_menu eq ".repo_tab_menu" &&
			[.repo_tab_menu entrycget 1 -command] eq [list repo_tab_assign_story $selected_now]} {Menu key opens the selected tab's menu}
		set bounds [repo_tab_bounds $selected_now]
		check {$bounds ne {} && $popup_y == [winfo rooty .repotabs] + [lindex $bounds 1] &&
			$popup_x == [winfo rootx .repotabs] + [lindex $bounds 0]} {Menu key anchors the menu under the selected tab}
		check {[.repotabs index @[lindex $bounds 0],[expr {[lindex $bounds 1] - 2}]] == [.repotabs index $selected_now]} {Anchor lies on the selected tab}
		rename tk_popup {}
		rename real_tk_popup tk_popup

		# Pinned recent repositories.
		set pin_other {}
		foreach tab [.repotabs tabs] {
			if {$tab ne [.repotabs select]} { set pin_other $::tab_path($tab); break }
		}
		check {[toggle_pinned_repo $pin_other]} {Pin a repository}
		check {[exec git config --global --get-all gui.pinnedrepo] eq [file normalize $pin_other]} {Pin persists in gui.pinnedrepo}
		populate_recent_tab_menu
		set rm .mbar.repository.recent
		check {[$rm entrycget 0 -command] eq "pinned_repos_dialog"} {Recent menu offers the pin dialog}
		set pinned_rows {}
		set recent_rows {}
		for {set i 0} {$i <= [$rm index end]} {incr i} {
			switch -- [$rm type $i] {
				checkbutton { lappend pinned_rows [$rm entrycget $i -label] }
				command { lappend recent_rows [$rm entrycget $i -label] }
			}
		}
		check {[llength $pinned_rows] == 1 && [repo_path_index $pinned_rows $pin_other] == 0} {Pinned repository shows a checkmark entry}
		check {[repo_path_index $recent_rows $pin_other] < 0} {Pinned repository is not repeated among recents}
		set pinned_entry {}
		for {set i 0} {$i <= [$rm index end]} {incr i} {
			if {[$rm type $i] eq "checkbutton"} { set pinned_entry $i; break }
		}
		set var [$rm entrycget $pinned_entry -variable]
		check {[set ::$var] == 1} {Pinned entry is checked}
		rename repo_open_or_select real_repo_open_or_select
		proc repo_open_or_select {path} { set ::opened_pin $path }
		$rm invoke $pinned_entry
		rename repo_open_or_select {}
		rename real_repo_open_or_select repo_open_or_select
		check {$::opened_pin eq $pin_other && [set ::$var] == 1} {Choosing a pinned entry opens it and keeps the pin}
		for {set i 0} {$i <= [$rm index end]} {incr i} {
			if {[$rm type $i] eq "command" && [string match {*Current Repository} [$rm entrycget $i -label]]} {
				check {[$rm entrycget $i -label] eq "Pin Current Repository"} {Current repository can be pinned from the menu}
				$rm invoke $i
			}
		}
		check {[llength [pinned_repo_paths]] == 2} {Pin Current Repository adds a pin}
		pinned_repos_dialog
		set t .pinned_repos.body.list
		set rows [$t children {}]
		check {[$t set [lindex $rows 0] pinned] eq "\u2611" && [$t set [lindex $rows 1] pinned] eq "\u2611"} {Dialog lists pins first and checked}
		$t focus [lindex $rows 1]
		pinned_repos_move .pinned_repos -1
		$t focus [lindex $rows 0]
		pinned_repos_toggle $t
		pinned_repos_save .pinned_repos
		check {![winfo exists .pinned_repos]} {Saving closes the pin dialog}
		check {[llength [pinned_repo_paths]] == 1 &&
			[repo_path_index [pinned_repo_paths] $pin_other] < 0} {Unchecked repository is unpinned}
		toggle_pinned_repo $pin_other
		pinned_repos_dialog
		set rows [$t children {}]
		$t focus [lindex $rows 1]
		pinned_repos_move .pinned_repos -1
		pinned_repos_save .pinned_repos
		check {[repo_path_index [pinned_repo_paths] $pin_other] == 0} {Move Up reorders pins}
		save_pinned_repos {}
		check {[catch {exec git config --global --get-all gui.pinnedrepo}]} {Clearing pins removes gui.pinnedrepo}

		# Hunk header explanations.
		check {[diff_hunk_explain "@@ -10,4 +10,5 @@ proc demo {}"] eq
			"Original file: lines 10-13 (4 lines)\nUpdated file: lines 10-14 (5 lines)\nContext: proc demo {}"} {Unified hunk header explained}
		check {[diff_hunk_explain "@@ -0,0 +1 @@"] eq
			"Original file: no lines; the added lines go at the start\nUpdated file: line 1"} {New-file hunk explained}
		check {[diff_hunk_explain "@@ -7,2 +6,0 @@"] eq
			"Original file: lines 7-8 (2 lines)\nUpdated file: no lines; the removed lines followed line 6"} {Deletion hunk explained}
		check {[string match "Combined diff of 2 parents*Parent 1: lines 1-3*Parent 2: line 4*Merge result: lines 1-5*" \
			[diff_hunk_explain "@@@ -1,3 -4 +1,5 @@@"]]} {Combined hunk header explained}
		check {[diff_hunk_explain "@@ not a header"] eq {} && [diff_hunk_explain "+@@ -1 +1 @@"] eq {}} {Other lines are not explained}
		set d $::ui_diff
		$d configure -state normal
		$d delete 1.0 end
		$d insert end "@@ -1,2 +1,3 @@ context\n" d_@ " line\n" {}
		$d configure -state disabled
		update
		set bbox [$d bbox 1.2]
		diff_hunk_tooltip $d [lindex $bbox 0] [lindex $bbox 1]
		set tooltip_command [lindex [after info $::repo_tab_hover_timer] 0]
		check {[string match {*Original file: lines 1-2*Context: context} [lindex $tooltip_command 1]]} {Hovering a hunk header schedules its explanation}
		check {[$d tag bind d_@ <Enter>] ne {} && [$d tag bind d_@ <Leave>] eq "diff_hunk_tooltip_hide"} {Hunk header tag has hover bindings}
		clear_diff
		check {$::repo_tab_hover_timer eq {} && !$::diff_hunk_tooltip} {Changing the diff hides the hunk tooltip}

		# Ahead/behind status, fast-forward pull, force-with-lease and remote tags.
		.repotabs select $::startup_tab
		update
		check {[dict get $::upstream_info upstream] eq "main" && [dict get $::upstream_info behind] == 1 &&
			[dict get $::upstream_info ahead] == 0} {Startup computes upstream tracking counts}
		check {$::upstream_status eq "\u21931"} {Branch header shows behind count}
		check {[$::startup_tab.branch.track cget -textvariable] eq "upstream_status"} {Branch control displays upstream status}
		repo_header_branch_tooltip
		set tooltip_command [lindex [after info $::repo_tab_hover_timer] 0]
		check {[string match {*Upstream main: 0 commit(s) ahead, 1 behind.*last fetch*} [lindex $tooltip_command 1]]} {Branch tooltip explains upstream counts}
		repo_tab_hide_tooltip
		check {[upstream_status_label [upstream_parse_track origin/x {[ahead 2, behind 3]}]] eq "\u21912 \u21933"} {Ahead and behind label}
		check {[upstream_status_label [upstream_parse_track origin/x {[gone]}]] eq "(upstream gone)"} {Gone upstream label}
		check {[upstream_status_label [upstream_parse_track origin/x {}]] eq {}} {In-sync upstream has no label}
		set ::commit_type amend
		rename error_popup real_error_popup
		proc error_popup {message} { set ::pull_error $message }
		set ::pull_error {}
		do_pull_ff
		check {[string match {*Amend*} $::pull_error]} {Pull is blocked in Amend mode}
		set ::commit_type normal
		rename error_popup {}
		rename real_error_popup error_popup
		set main_head [exec git -C $::startup_path rev-parse main]
		do_pull_ff
		set waited 0
		while {[exec git -C $::startup_path rev-parse HEAD] ne $main_head && $waited < 200} {
			after 50 {set ::pull_tick 1}
			vwait ::pull_tick
			incr waited
		}
		check {[exec git -C $::startup_path rev-parse HEAD] eq $main_head} {Fast-forward pull updates the branch}
		set waited 0
		while {$::upstream_status ne {} && $waited < 200} {
			after 50 {set ::pull_tick 1}
			vwait ::pull_tick
			incr waited
		}
		check {[dict get $::upstream_info behind] == 0 && $::upstream_status eq {}} {Pull refreshes the upstream status}
		set ::chain_final {}
		set chain_console [console::new "chain test" "chain test"]
		console_chain_finally $chain_console [list [list exec git rev-parse --verify refs/heads/no-such-branch]] \
			[list set ::chain_final ran]
		set waited 0
		while {$::chain_final eq {} && $waited < 200} {
			after 50 {set ::pull_tick 1}
			vwait ::pull_tick
			incr waited
		}
		check {$::chain_final eq "ran"} {Status refresh runs even when a remote command fails}
		set waited 0
		while {$::rescan_active > 0 && $waited < 200} {
			after 50 {set ::pull_tick 1}
			vwait ::pull_tick
			incr waited
		}

		rename console::new real_console_new
		rename console::exec real_console_exec
		proc console::new {args} { return fake_console }
		proc console::exec {console command args} {
			lappend ::console_commands $command
			if {$::console_run} { ::exec {*}$command 2>@1 }
		}
		set ::console_commands {}
		set ::console_run 0
		toplevel .fakepush
		ttk::frame .fakepush.source
		listbox .fakepush.source.l
		.fakepush.source.l insert end main
		.fakepush.source.l selection set 0
		set ::push_urltype remote
		set ::push_remote origin
		set ::push_force 0
		set ::push_force_lease 1
		set ::push_thin 0
		set ::push_tags 0
		start_push_anywhere_action .fakepush
		set push_command [lindex $::console_commands end]
		check {"--force-with-lease" in $push_command && "--force" ni $push_command} {Push can force with lease}
		set ::console_run 1

		remote_tags::dialog
		set rt .remote_tags
		check {[winfo exists $rt] && $remote_tags::remote eq "origin"} {Tags dialog defaults to origin}
		check {[lsort [$rt.lists.local.l get 0 end]] eq {v1 v2}} {Tags dialog lists local tags}
		proc wait_remote_tags {} {
			remote_tags::load_remote
			set waited 0
			while {$remote_tags::fd ne {} && $waited < 200} {
				after 50 {set ::tag_tick 1}
				vwait ::tag_tick
				incr waited
			}
			return [.remote_tags.lists.remote.l get 0 end]
		}
		check {[wait_remote_tags] eq {v1}} {Remote tags load from the remote}
		auto_load ask_popup
		rename ask_popup real_ask_popup
		proc ask_popup {message} { set ::tag_question $message; return yes }
		$rt.lists.local.l selection clear 0 end
		$rt.lists.local.l selection set [lsearch -exact [$rt.lists.local.l get 0 end] v2]
		remote_tags::push_selected
		check {[string match {*v2*origin*not replaced*} $::tag_question]} {Tag push asks for confirmation}
		check {[$rt.lists.remote.l size] == 0 && [string match {*changed*refresh*} [$rt.lists.remote.status cget -text]]} {Changing remote tags invalidates the list}
		check {[wait_remote_tags] eq {v1 v2}} {Selected local tag is pushed}
		$rt.lists.remote.l selection set 0
		remote_tags::delete_selected
		check {[string match {*Delete tag v1 from remote origin*} $::tag_question]} {Remote tag deletion asks for confirmation}
		check {[wait_remote_tags] eq {v2}} {Selected remote tag is deleted}
		check {[exec git -C $::startup_path tag --list v1] eq "v1"} {Deleting a remote tag keeps the local tag}
		remote_tags::load_remote
		check {[$rt.top.load cget -state] eq "disabled"} {Load is disabled while loading}
		remote_tags::invalidate
		check {[$rt.top.load cget -state] eq "normal" && $remote_tags::fd eq {}} {Cancelling a load re-enables Load}
		set no_remote_tab {}
		set saved_git_env [list $::env(GIT_DIR) $::env(GIT_WORK_TREE)]
		unset ::env(GIT_DIR) ::env(GIT_WORK_TREE)
		foreach tab [.repotabs tabs] {
			if {[catch {exec git -C $::tab_path($tab) remote} r] == 0 && $r eq {}} { set no_remote_tab $tab; break }
		}
		lassign $saved_git_env ::env(GIT_DIR) ::env(GIT_WORK_TREE)
		check {$no_remote_tab ne {}} {A repository without remotes is open}
		.repotabs select $no_remote_tab
		update
		rename error_popup real_error_popup
		proc error_popup {message} { set ::tags_error $message }
		set ::tags_error {}
		remote_tags::dialog
		check {$::tags_error eq "This repository has no remotes." && ![winfo exists $rt]} {Tags dialog uses the active repository's remotes}
		rename error_popup {}
		rename real_error_popup error_popup
		.repotabs select $::startup_tab
		update
		rename ask_popup {}
		rename real_ask_popup ask_popup
		destroy $rt .fakepush
		rename console::new {}
		rename console::exec {}
		rename real_console_new console::new
		rename real_console_exec console::exec
		after 50 {
			check {![winfo exists .options_editor.global.storypath]} {Story path setting removed}
			do_save_config .options_editor
		}
		do_options
		check {[$selected.story.title cget -text] eq "Story: 191750 - Example story 191750"} {Saving options preserves story metadata}
		close_repo_tab_widget $target
		update
		check {[llength [.repotabs tabs]] == 3} {Closing live story member keeps other tabs}
		check {[.repotabs select] ne {} &&
			[repoctx::current] eq $::tab_ctx([.repotabs select])} {Closing active member switches to survivor context}
		puts "PASS: $::checks full application startup checks"
		destroy .
		set ::startup_done 1
	}
	after 100 verify_startup
	vwait startup_done
	exit 0
}

proc mc {text args} { return [format $text {*}$args] }
proc strcat {args} { return [join $args {}] }
proc is_Windows {} { return [expr {$::tcl_platform(platform) eq "windows"}] }
proc is_MacOSX {} { return 0 }
proc error_popup {message} { lappend ::errors $message }
proc get_global_config {name} {
	if {[info exists ::global_config($name)]} { return $::global_config($name) }
	return {}
}
proc git {args} { return [exec git {*}$args] }
proc save_repo_tab_session {} { incr ::session_saves }
proc Dialog {w args} { toplevel $w {*}$args }
source [file join [file dirname [info script]] .. lib story.tcl]
proc ado_story_command {key} {
	return [list [info nameofexecutable] $::story_test_worker --worker [lindex $key 1]]
}
proc sanitize_command_line {command index} { return $command }

set source_file [open [file join [file dirname [info script]] .. git-gui.sh] r]
set source_text [read $source_file]
close $source_file
check {[info complete $source_text]} {Complete Tcl source}

proc load_procedure {name} {
	set start [string first "proc $name " $::source_text]
	if {$start < 0} { error "Missing procedure: $name" }
	set body {}
	foreach line [split [string range $::source_text $start end] "\n"] {
		append body $line "\n"
		if {[info complete $body]} { uplevel #0 $body; return }
	}
	error "Incomplete procedure: $name"
}
foreach name {
	is_many_config load_current_branch load_upstream_status upstream_parse_track
	upstream_status_label repo_tab_save_story repo_tab_accept_story
	repo_tab_assign_story repo_tab_right_click repo_tab_drag_press
	repo_tab_drag_motion repo_tab_drag_release close_repo_tab_widget
} { load_procedure $name }

set root [file normalize [file join [pwd] "git-gui tab tests-[pid]"]]
if {[file exists $root]} { error "Fixture directory already exists: $root" }
file mkdir $root
set saved_env [dict create]
foreach name {GIT_DIR GIT_WORK_TREE GIT_CONFIG_GLOBAL GIT_CONFIG_NOSYSTEM} {
	if {[info exists env($name)]} { dict set saved_env $name $env($name) }
	unset -nocomplain env($name)
}
set env(GIT_CONFIG_GLOBAL) [file join $root global.gitconfig]
set env(GIT_CONFIG_NOSYSTEM) 1
set errors {}
set session_saves 0
set initial_dir [pwd]

proc add_tab {name path} {
	set tab .repotabs.$name
	ttk::frame $tab
	set gitdir [file normalize [exec git -C $path rev-parse --absolute-git-dir]]
	repo_tab_add $tab $gitdir $path [file tail $path]
	set ::tab_path($tab) $path
	return $tab
}
proc forget_tab {tab} {
	.repotabs forget $tab
	destroy $tab
	unset ::repo_tab_family($tab)
	repo_tab_refresh_groups
}
proc config_values {} {
	if {[catch {exec git config --global --get-all gui.tabstory} result options]} {
		set code [dict get $options -errorcode]
		if {[lindex $code 0] eq "CHILDSTATUS" && [lindex $code 2] == 1} { return {} }
		return -options $options $result
	}
	return [split $result "\n"]
}

set failed 0
try {
	set reports [file join $root reports]
	set snowflake [file join $root snowflake-db]
	set other [file join $root other]
	foreach path [list $reports $snowflake $other] {
		exec git init -q -b main $path
		exec git -C $path -c user.name=TabTest -c user.email=tab@example.invalid \
			commit -q --allow-empty -m fixture
	}
	set wt1 [file join $root reports-first]
	set wt2 [file join $root reports-second]
	exec git -C $reports worktree add -q -b t/191750-first $wt1
	exec git -C $reports worktree add -q -b t/192583-second $wt2
	exec git -C $snowflake checkout -q -b t/191750-schema

	set start [string first {ttk::notebook .repotabs} $source_text]
	set stop [string first {ttk::frame .repotabs.repo0} $source_text $start]
	eval [string range $source_text $start [expr {$stop - 1}]]
	set main [add_tab main $reports]
	set first [add_tab first $wt1]
	set second [add_tab second $wt2]
	set schema [add_tab schema $snowflake]
	set unrelated [add_tab other $other]
	update
	check {$errors eq {}} {Opening repositories produces no errors}
	check {$repo_tab_grouping eq "repository"} {Repository grouping is the default}
	check {[is_many_config gui.tabstory]} {Story assignments are multivalued config}
	check {[.tab_controls.menu type 1] eq "radiobutton" &&
		[.tab_controls.menu type 2] eq "radiobutton" &&
		[.tab_controls.menu type 3] eq "radiobutton"} {Grouping choices are mutually exclusive}
	check {[winfo exists .group_expand] && [winfo exists .group_collapse]} {Separate group controls preserved}
	check {[.tab_controls.menu index end] == 3} {Tabs menu contains grouping choices only}
	check {[.group_expand cget -state] eq "disabled" &&
		[.group_collapse cget -state] eq "normal"} {Initial expand/collapse states}
	set repo_key [repo_tab_group_key $main]
	check {$repo_key eq [repo_tab_group_key $first]} {Linked worktrees share repository group}
	check {[.repotabs tab $first -text] eq "first"} {Repository labels remain short}
	check {[.repotabs tab $main -image] eq [.repotabs tab $second -image]} {Repository color shared}

	foreach {branch expected} {
		t/191750-fix 191750 story/192583 192583 bug/12_fix 12 task/34/subtask 34
		main {} release/2026-11 {} feature/191750 {} t/191750suffix {} t/0191750-fix {}
		{} {}
	} {
		dict set repo_tab_family($unrelated) branch $branch
		check {[repo_tab_story $unrelated] eq $expected} "Explicit story detection: $branch"
	}
	dict set repo_tab_family($unrelated) branch main

	.repotabs select $first
	set before_order [.repotabs tabs]
	.group_collapse invoke
	check {[.repotabs tab $main -text] eq "reports (+2)"} {Repository collapsed count}
	check {[.repotabs select] eq $main} {Collapse selects visible representative}
	set repo_tab_representative($repo_key) $second
	repo_tab_refresh_groups
	check {[.repotabs tab $second -text] eq "reports - second (+2)"} {Remembered worktree has repository prefix}
	check {[.repotabs tab $first -state] eq "hidden"} {Collapsed members are hidden}
	set repo_order [.repotabs tabs]
	repo_tab_set_grouping story
	update
	check {$errors eq {}} {Changing grouping produces no errors}
	check {[exec git config --global --get gui.tabgrouping] eq "story"} {Grouping persisted}
	check {$repo_tab_grouping_choice eq "story"} {Menu reflects active grouping}
	check {[.repotabs select] eq $second} {Grouping switch preserves active tab}
	check {[.repotabs tab $first -state] eq "normal"} {Story view reveals repository-hidden tab}
	check {[repo_tab_group_key $first] eq [repo_tab_group_key $schema]} {Story spans repositories}
	check {[.repotabs tab $first -image] eq [.repotabs tab $schema -image]} {Story members share color}
	check {[.repotabs tab $first -text] eq "191750 | reports - first"} {Story worktree label names repository}
	check {[.repotabs tab $schema -text] eq "191750 | snowflake-db"} {Story main label names repository}
	check {[lrange [.repotabs tabs] end-1 end] eq [list $main $unrelated]} {Unassigned tabs are at end}
	check {[.repotabs tab $main -image] eq {} && [.repotabs tab $unrelated -image] eq {}} {Unassigned tabs have no group color}
	set story_key [repo_tab_group_key $first]
	.group_collapse invoke
	check {[.repotabs tab $first -text] eq "191750 (+1)"} {Collapsed story label and count}
	check {[.repotabs tab $schema -state] eq "hidden"} {Cross-repository member hidden}
	check {[.repotabs tab $main -state] eq "normal" &&
		[.repotabs tab $unrelated -state] eq "normal"} {Unassigned tabs never collapse together}
	check {[.group_expand cget -state] eq "normal" &&
		[.group_collapse cget -state] eq "disabled"} {Collapsed button states}
	.group_expand invoke
	check {[.repotabs tab $schema -state] eq "normal"} {Expand button reveals story members}
	.group_collapse invoke

	.repotabs select $schema
	repo_tab_track_selection
	repo_tab_refresh_groups
	check {[.repotabs select] eq $schema && [.repotabs tab $schema -state] eq "normal"} {Selecting hidden tab reveals it}
	check {$repo_tab_representative($story_key) eq $schema} {Hidden selection becomes representative}
	repo_tab_set_grouping none
	update
	set none_order [.repotabs tabs]
	foreach tab $none_order {
		check {[.repotabs tab $tab -state] eq "normal"} {None shows every tab}
		check {[.repotabs tab $tab -image] eq {}} {None removes grouping swatches}
	}
	check {[.group_expand cget -state] eq "disabled" &&
		[.group_collapse cget -state] eq "disabled"} {None disables group actions}
	.repotabs insert 0 $unrelated
	set none_order [.repotabs tabs]
	repo_tab_set_grouping repository
	check {[.repotabs tabs] eq $repo_order} {Repository ordering restored}
	check {$repo_tab_collapsed($repo_key)} {Repository collapse state restored}
	check {[.repotabs select] eq $schema} {Switch to collapsed repository preserves selection}
	repo_tab_set_all 0
	repo_tab_set_grouping story
	check {$repo_tab_collapsed($story_key)} {Repository expand does not change story collapse}
	check {[.repotabs select] eq $schema} {Return to collapsed story preserves active tab}
	repo_tab_set_grouping none
	check {[.repotabs tabs] eq $none_order} {Manual ungrouped order restored}
	repo_tab_set_grouping story
	repo_tab_set_all 0

	check {[repo_tab_save_story $unrelated { 191750 }]} {Manual assignment accepted}
	check {[repo_tab_story $unrelated] eq "191750"} {Override changes grouping}
	check {[llength [config_values]] == 1} {Assignment persisted once}
	check {[repo_tab_save_story $unrelated 192583]} {Assignment replaced}
	check {[llength [config_values]] == 1} {Replacement does not duplicate config}
	set prior [config_values]
	check {![repo_tab_save_story $unrelated bad]} {Invalid story rejected}
	check {[config_values] eq $prior} {Invalid story cannot change saved data}
	check {[llength $errors] == 1} {Invalid story reported}
	set errors {}
	check {[repo_tab_save_story $unrelated {}]} {Blank restores automatic detection}
	check {[repo_tab_story $unrelated] eq {}} {Clearing override removes story group}
	check {[config_values] eq {}} {Cleared override removed from config}
	check {[repo_tab_save_story $first 192583]} {Override takes precedence over branch}
	check {[repo_tab_story $first] eq "192583"} {Override wins}
	check {[repo_tab_save_story $first {}] && [repo_tab_story $first] eq "191750"} {Clearing returns to branch story}

	repo_tab_assign_story $unrelated
	check {[.repo_tab_story.number get] eq {}} {Automatic assignment dialog starts blank}
	.repo_tab_story.number insert 0 191750
	.repo_tab_story.buttons.save invoke
	check {![winfo exists .repo_tab_story]} {Successful dialog save closes it}
	check {[repo_tab_story $unrelated] eq "191750"} {Dialog saves target tab}
	repo_tab_assign_story $unrelated
	check {[.repo_tab_story.number get] eq "191750"} {Dialog shows saved override}
	.repo_tab_story.buttons.cancel invoke
	repo_tab_save_story $unrelated {}

	.repotabs select $first
	set _gitworktree $wt1
	cd $wt1
	exec git checkout -q -b task/192583-refresh
	load_current_branch
	check {$current_branch eq "task/192583-refresh"} {Real branch refresh uses chosen repository}
	check {[repo_tab_story $first] eq "192583"} {Branch refresh regroups tab}
	check {[.repotabs select] eq $first} {Branch refresh preserves active tab}
	repo_tab_set_all 1
	.repotabs select $first
	repo_tab_track_selection
	repo_tab_refresh_groups
	exec git checkout -q t/191750-first
	load_current_branch
	check {[.repotabs select] eq $first && [.repotabs tab $first -state] eq "normal"} {Moving into collapsed story preserves active tab}
	exec git checkout -q --detach
	load_current_branch
	check {$is_detached && [repo_tab_story $first] eq {}} {Detached HEAD has no automatic story}
	cd $initial_dir

	# Force a config error, rather than touching the developer's configuration.
	set config_file $env(GIT_CONFIG_GLOBAL)
	set env(GIT_CONFIG_GLOBAL) [file join $root missing config]
	set old_mode $repo_tab_grouping
	repo_tab_set_grouping repository
	check {$repo_tab_grouping eq $old_mode && $repo_tab_grouping_choice eq $old_mode} {Failed mode save leaves view and menu intact}
	check {![repo_tab_save_story $unrelated 191750]} {Failed assignment save returns failure}
	check {[repo_tab_story $unrelated] eq {}} {Failed assignment leaves state intact}
	check {[llength $errors] == 2} {Config failures explicitly reported}
	set errors {}
	set env(GIT_CONFIG_GLOBAL) $config_file

	repo_tab_set_grouping repository
	repo_tab_set_all 0
	# Exercise the existing +/- hit target without depending on theme geometry.
	rename .repotabs actual_notebook
	proc .repotabs {command args} {
		if {$command eq "identify"} { return label }
		if {$command eq "index" && [string match @* [lindex $args 0]]} {
			return [actual_notebook index $::clicked_tab]
		}
		return [actual_notebook $command {*}$args]
	}
	set clicked_tab $second
	check {[repo_tab_toggle_at 0 0] == 1} {Minus click handled}
	check {$repo_tab_representative($repo_key) eq $second} {Clicked tab represents collapsed group}
	check {[repo_tab_toggle_at 0 0] == 1 && !$repo_tab_collapsed($repo_key)} {Plus expands same group}
	set clicked_tab $unrelated
	check {[repo_tab_toggle_at 0 0] == 0} {Singleton click does not consume selection}
	rename .repotabs {}
	rename actual_notebook .repotabs
	.repotabs select $schema
	set repo_tab_representative($repo_key) $second
	forget_tab $second
	check {$repo_tab_representative($repo_key) eq $main} {Closed representative falls back safely}
	repo_tab_set_grouping none
	check {[llength [.repotabs tabs]] == 4} {Mode restore ignores closed tabs}
	check {$errors eq {}} {No unexpected errors}
	puts "PASS: $checks tab grouping checks"
	repo_tab_save_story $first 191750
	exec git config --global gui.tabgrouping story
	exec git config --global gui.restoretabs true
	foreach path [list $wt1 $reports $snowflake $wt2] {
		exec git config --global --add gui.sessionrepo $path
	}
	exec git config --global gui.sessionactive $wt1
	# The startup worktree tracks local main, which gains one commit, and the
	# repository gets a bare origin holding tag v1 (local v2 is unpushed).
	unset -nocomplain env(GIT_DIR) env(GIT_WORK_TREE)
	exec git -C $reports -c user.name=TabTest -c user.email=tab@example.invalid \
		commit -q --allow-empty -m ahead
	exec git -C $wt1 checkout -q t/191750-first
	exec git -C $wt1 branch -q --set-upstream-to=main
	set origin [file join $root origin.git]
	exec git clone -q --bare $reports $origin
	exec git -C $reports remote add origin $origin
	exec git -C $reports tag v1
	exec git -C $reports tag v2
	exec git -C $reports push -q origin refs/tags/v1 2>@1
	puts [exec [info nameofexecutable] [info script] --startup $wt1 2>@1]
} on error {message options} {
	puts stderr [dict get $options -errorinfo]
	set failed 1
} finally {
	foreach timer [after info] { after cancel $timer }
	destroy .
	cd $initial_dir
	foreach name {GIT_DIR GIT_WORK_TREE GIT_CONFIG_GLOBAL GIT_CONFIG_NOSYSTEM} {
		unset -nocomplain env($name)
	}
	dict for {name value} $saved_env { set env($name) $value }
	file delete -force $root
}
exit $failed
