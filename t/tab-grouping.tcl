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
	after 30000 { puts stderr "Timed out waiting for full application startup"; exit 1 }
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
		proc tk_popup {args} {}
		repo_tab_right_click 20 10
		rename tk_popup {}
		rename real_tk_popup tk_popup
		check {[.repo_tab_menu entrycget 0 -command] eq [list repo_tab_list_worktrees $clicked]} {Context menu preserves worktree picker for clicked tab}
		check {[.repo_tab_menu entrycget 1 -command] eq [list repo_tab_assign_story $clicked]} {Context menu assigns story to clicked tab}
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
	is_many_config load_current_branch repo_tab_save_story repo_tab_accept_story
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
