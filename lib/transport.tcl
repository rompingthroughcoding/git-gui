# git-gui transport (fetch/push) support
# Copyright (C) 2006, 2007 Shawn Pearce

proc fetch_from {remote} {
	set w [console::new \
		[mc "fetch %s" $remote] \
		[mc "Fetching new changes from %s" $remote]]
	set cmds [list]
	lappend cmds [list exec git fetch $remote]
	if {[is_config_true gui.pruneduringfetch]} {
		lappend cmds [list exec git remote prune $remote]
	}
	console_chain_finally $w $cmds [list upstream_status_refresh $::_gitdir]
}

proc prune_from {remote} {
	set w [console::new \
		[mc "remote prune %s" $remote] \
		[mc "Pruning tracking branches deleted from %s" $remote]]
	console_chain_finally $w [list [list exec git remote prune $remote]] \
		[list upstream_status_refresh $::_gitdir]
}

proc fetch_from_all {} {
	set w [console::new \
		[mc "fetch all remotes"] \
		[mc "Fetching new changes from all remotes"]]

	set cmd [list git fetch --all]
	if {[is_config_true gui.pruneduringfetch]} {
		lappend cmd --prune
	}

	console_chain_finally $w [list [concat exec $cmd]] \
		[list upstream_status_refresh $::_gitdir]
}

proc prune_from_all {} {
	global all_remotes

	set w [console::new \
		[mc "remote prune all remotes"] \
		[mc "Pruning tracking branches deleted from all remotes"]]

	set cmd [list git remote prune]

	foreach r $all_remotes {
		lappend cmd $r
	}

	console_chain_finally $w [list [concat exec $cmd]] \
		[list upstream_status_refresh $::_gitdir]
}

# Like console::chain for a list of {exec ...} commands, but $final runs once
# the chain ends, whether it succeeded or stopped at a failing command, so
# partially applied remote updates are still reflected.
proc console_chain_finally {w cmds final {ok 1}} {
	if {$ok && [llength $cmds] > 0} {
		console::exec $w [lrange [lindex $cmds 0] 1 end] \
			[list console_chain_finally $w [lrange $cmds 1 end] $final]
		return
	}
	catch {uplevel #0 $final}
	console::done $w $ok
}

# Remote-tracking refs may have changed: refresh the ahead/behind status if
# the repository that ran the command is still active.
proc upstream_status_refresh {gitdir} {
	if {$::_gitdir eq $gitdir} { catch load_upstream_status }
}

# Fast-forward the current branch to its configured upstream. Merges and
# rebases are never attempted; diverged branches are left unchanged.
proc do_pull_ff {} {
	global current_branch commit_type upstream_info

	if {$current_branch eq {}} {
		error_popup [mc "Pull requires a checked-out branch; HEAD is detached."]
		return
	}
	if {$commit_type eq {merge}} {
		error_popup [mc "Finish or abort the merge in progress before pulling."]
		return
	}
	if {[string match amend* $commit_type]} {
		error_popup [mc "Leave Amend mode before pulling."]
		return
	}
	catch load_upstream_status
	if {$upstream_info eq {}} {
		error_popup [mc "Branch %s has no upstream branch to pull from." $current_branch]
		return
	}
	if {[dict get $upstream_info gone]} {
		error_popup [mc "The upstream branch %s no longer exists." [dict get $upstream_info upstream]]
		return
	}

	set upstream [dict get $upstream_info upstream]
	set w [console::new \
		[mc "pull %s" $upstream] \
		[mc "Fast-forwarding %s to %s" $current_branch $upstream]]
	console_chain_finally $w [list [list exec git pull --ff-only]] \
		[list pull_ff_finished $::_gitdir]
}

# Even a refused pull has fetched, so refresh the status and rescan.
proc pull_ff_finished {gitdir} {
	if {$::_gitdir ne $gitdir} return
	catch load_upstream_status
	set tab [.repotabs select]
	if {$tab ne {}} {
		repo_tab_request_scan $tab
	} else {
		do_rescan
	}
}

proc push_to {remote} {
	set w [console::new \
		[mc "push %s" $remote] \
		[mc "Pushing changes to %s" $remote]]
	set cmd [list git push]
	lappend cmd -v
	lappend cmd $remote
	console::exec $w $cmd
}

proc start_push_anywhere_action {w} {
	global push_urltype push_remote push_url push_thin push_tags
	global push_force push_force_lease
	global repo_config

	set is_mirror 0
	set r_url {}
	switch -- $push_urltype {
	remote {
		set r_url $push_remote
		catch {set is_mirror $repo_config(remote.$push_remote.mirror)}
	}
	url {set r_url $push_url}
	}
	if {$r_url eq {}} return

	set cmd [list git push]
	lappend cmd -v
	if {$push_thin} {
		lappend cmd --thin
	}
	if {$push_force} {
		lappend cmd --force
	} elseif {$push_force_lease} {
		lappend cmd --force-with-lease
	}
	if {$push_tags} {
		lappend cmd --tags
	}
	lappend cmd $r_url
	if {$is_mirror} {
		set cons [console::new \
			[mc "push %s" $r_url] \
			[mc "Mirroring to %s" $r_url]]
	} else {
		set cnt 0
		foreach i [$w.source.l curselection] {
			set b [$w.source.l get $i]
			lappend cmd "refs/heads/$b:refs/heads/$b"
			incr cnt
		}
		if {$cnt == 0} {
			return
		} elseif {$cnt == 1} {
			set unit branch
		} else {
			set unit branches
		}

		set cons [console::new \
			[mc "push %s" $r_url] \
			[mc "Pushing %s %s to %s" $cnt $unit $r_url]]
	}
	console::exec $cons $cmd
	destroy $w
}

trace add variable push_remote write \
	[list radio_selector push_urltype remote]

proc do_push_anywhere {} {
	global all_remotes current_branch
	global push_urltype push_remote push_url push_thin push_tags
	global push_force push_force_lease

	set w .push_setup
	toplevel $w
	catch {wm attributes $w -type dialog}
	wm withdraw $w
	wm geometry $w "+[winfo rootx .]+[winfo rooty .]"
	pave_toplevel $w

	ttk::label $w.header -text [mc "Push Branches"] \
		-font font_uibold -anchor center
	pack $w.header -side top -fill x

	ttk::frame $w.buttons
	ttk::button $w.buttons.create -text [mc Push] \
		-default active \
		-command [list start_push_anywhere_action $w]
	pack $w.buttons.create -side right
	ttk::button $w.buttons.cancel -text [mc "Cancel"] \
		-default normal \
		-command [list destroy $w]
	pack $w.buttons.cancel -side right -padx 5
	pack $w.buttons -side bottom -fill x -pady 10 -padx 10

	ttk::labelframe $w.source -text [mc "Source Branches"]
	slistbox $w.source.l \
		-height 10 \
		-width 70 \
		-selectmode extended
	foreach h [load_all_heads] {
		$w.source.l insert end $h
		if {$h eq $current_branch} {
			$w.source.l select set end
			$w.source.l yview end
		}
	}
	pack $w.source.l -side left -fill both -expand 1
	pack $w.source -fill both -expand 1 -pady 5 -padx 5

	ttk::labelframe $w.dest -text [mc "Destination Repository"]
	if {$all_remotes ne {}} {
		ttk::radiobutton $w.dest.remote_r \
			-text [mc "Remote:"] \
			-value remote \
			-variable push_urltype
		ttk::combobox $w.dest.remote_m -state readonly \
			-exportselection false \
			-textvariable push_remote \
			-values $all_remotes
		grid $w.dest.remote_r $w.dest.remote_m -sticky w
		if {[lsearch -sorted -exact $all_remotes origin] != -1} {
			set push_remote origin
		} else {
			set push_remote [lindex $all_remotes 0]
		}
		set push_urltype remote
	} else {
		set push_urltype url
	}
	ttk::radiobutton $w.dest.url_r \
		-text [mc "Arbitrary Location:"] \
		-value url \
		-variable push_urltype
	ttk::entry $w.dest.url_t \
		-width 50 \
		-textvariable push_url \
		-validate key \
		-validatecommand {
			if {%d == 1 && [regexp {\s} %S]} {return 0}
			if {%d == 1 && [string length %S] > 0} {
				set push_urltype url
			}
			return 1
		}
	grid $w.dest.url_r $w.dest.url_t -sticky we -padx {0 5}
	grid columnconfigure $w.dest 1 -weight 1
	pack $w.dest -anchor nw -fill x -pady 5 -padx 5

	ttk::labelframe $w.options -text [mc "Transfer Options"]
	ttk::checkbutton $w.options.force \
		-text [mc "Force overwrite existing branch (may discard changes)"] \
		-variable push_force \
		-command {if {$push_force} {set push_force_lease 0}}
	grid $w.options.force -columnspan 2 -sticky w
	ttk::checkbutton $w.options.lease \
		-text [mc "Force with lease (overwrite only if the remote branch has not moved since your last fetch)"] \
		-variable push_force_lease \
		-command {if {$push_force_lease} {set push_force 0}}
	grid $w.options.lease -columnspan 2 -sticky w
	ttk::checkbutton $w.options.thin \
		-text [mc "Use thin pack (for slow network connections)"] \
		-variable push_thin
	grid $w.options.thin -columnspan 2 -sticky w
	ttk::checkbutton $w.options.tags \
		-text [mc "Include tags"] \
		-variable push_tags
	grid $w.options.tags -columnspan 2 -sticky w
	grid columnconfigure $w.options 1 -weight 1
	pack $w.options -anchor nw -fill x -pady 5 -padx 5

	set push_url {}
	set push_force 0
	set push_force_lease 0
	set push_thin 0
	set push_tags 0

	bind $w <Visibility> "grab $w; focus $w.buttons.create"
	bind $w <Key-Escape> "destroy $w"
	bind $w <Key-Return> [list start_push_anywhere_action $w]
	wm title $w [mc "%s (%s): Push" [appname] [reponame]]
	wm deiconify $w
	tkwait window $w
}
