# git-gui remote tag management: list a remote's tags, push one local tag,
# or delete one remote tag. Pushes never replace an existing remote tag, and
# deleting a remote tag leaves local tags and all branches alone.

namespace eval remote_tags {
	variable w .remote_tags
	variable remote {}
	variable gitdir {}
	variable fd {}
	variable buffer {}
}

proc remote_tags::dialog {} {
	variable w
	variable remote
	variable gitdir

	if {[winfo exists $w]} { destroy $w }
	# Remotes of the active repository; the startup list may belong to
	# another tab.
	if {[catch {git remote} out]} {
		error_popup [strcat [mc "Unable to list remotes"] ":\n\n" $out]
		return
	}
	set remotes [lsort [split $out "\n"]]
	if {$remotes eq {}} {
		error_popup [mc "This repository has no remotes."]
		return
	}
	set gitdir $::_gitdir

	toplevel $w
	wm title $w [mc "%s (%s): Tags" [appname] [reponame]]
	wm transient $w .
	wm geometry $w 760x460
	wm minsize $w 520 300

	ttk::frame $w.top
	ttk::label $w.top.l -text [mc "Remote:"]
	ttk::combobox $w.top.remote -state readonly -exportselection false \
		-textvariable remote_tags::remote -values $remotes
	ttk::button $w.top.load -text [mc "Load Remote Tags"] -command remote_tags::load_remote
	pack $w.top.l -side left
	pack $w.top.remote -side left -padx 6
	pack $w.top.load -side left
	pack $w.top -side top -fill x -padx 10 -pady 8
	if {[lsearch -exact $remotes origin] >= 0} {
		set remote origin
	} else {
		set remote [lindex $remotes 0]
	}
	bind $w.top.remote <<ComboboxSelected>> remote_tags::invalidate

	ttk::frame $w.buttons
	ttk::button $w.buttons.close -text [mc "Close"] -command [list destroy $w]
	pack $w.buttons.close -side right
	pack $w.buttons -side bottom -fill x -padx 10 -pady 10

	ttk::frame $w.lists
	ttk::labelframe $w.lists.local -text [mc "Local Tags"]
	slistbox $w.lists.local.l -selectmode browse -exportselection false -width 30
	ttk::button $w.lists.local.push -text [mc "Push Selected Local Tag..."] \
		-command remote_tags::push_selected
	pack $w.lists.local.push -side bottom -anchor w -padx 4 -pady 4
	pack $w.lists.local.l -side top -fill both -expand 1 -padx 4 -pady 4

	ttk::labelframe $w.lists.remote -text [mc "Remote Tags"]
	slistbox $w.lists.remote.l -selectmode browse -exportselection false -width 30
	ttk::label $w.lists.remote.status -anchor w
	ttk::button $w.lists.remote.delete -text [mc "Delete Selected Remote Tag..."] \
		-command remote_tags::delete_selected
	pack $w.lists.remote.delete -side bottom -anchor w -padx 4 -pady 4
	pack $w.lists.remote.status -side bottom -fill x -padx 4
	pack $w.lists.remote.l -side top -fill both -expand 1 -padx 4 -pady 4

	grid $w.lists.local $w.lists.remote -sticky nsew -padx 4
	grid columnconfigure $w.lists {0 1} -weight 1 -uniform lists
	grid rowconfigure $w.lists 0 -weight 1
	pack $w.lists -side top -fill both -expand 1 -padx 6

	bind $w <Escape> [list destroy $w]
	bind $w <Destroy> {if {"%W" eq $remote_tags::w} remote_tags::cancel_load}

	load_local
	invalidate
}

# Actions run git in the active repository, so refuse them after the user
# switched to another repository tab.
proc remote_tags::same_repository {} {
	variable gitdir
	if {$::_gitdir eq $gitdir} { return 1 }
	error_popup [mc "The active repository changed. Close and reopen the Tags dialog."]
	return 0
}

proc remote_tags::load_local {} {
	variable w
	set list $w.lists.local.l
	$list delete 0 end
	if {[catch {git for-each-ref --sort=-creatordate --format=%(refname:strip=2) refs/tags} out]} {
		error_popup [strcat [mc "Unable to list local tags"] ":\n\n" $out]
		return
	}
	foreach tag [split $out "\n"] {
		if {$tag ne {}} { $list insert end $tag }
	}
}

proc remote_tags::set_status {text} {
	variable w
	if {[winfo exists $w.lists.remote.status]} {
		$w.lists.remote.status configure -text $text
	}
}

# Clear the remote list; it is reloaded only on request.
proc remote_tags::invalidate {{text {}}} {
	variable w
	cancel_load
	if {![winfo exists $w]} return
	$w.lists.remote.l delete 0 end
	if {$text eq {}} { set text [mc "Not loaded. Click Load Remote Tags."] }
	set_status $text
}

proc remote_tags::cancel_load {} {
	variable w
	variable fd
	if {$fd ne {}} {
		catch {close $fd}
		set fd {}
	}
	if {[winfo exists $w.top.load]} { $w.top.load configure -state normal }
}

proc remote_tags::load_remote {} {
	variable w
	variable remote
	variable fd
	variable buffer
	if {$remote eq {} || ![same_repository]} return
	invalidate
	set_status [mc "Loading tags from %s..." $remote]
	$w.top.load configure -state disabled
	set buffer {}
	if {[catch {set fd [git_read [list ls-remote --tags --refs $remote] [list 2>@1]]} err]} {
		set fd {}
		$w.top.load configure -state normal
		set_status [strcat [mc "Unable to load remote tags"] ": " $err]
		return
	}
	fconfigure $fd -blocking 0 -translation lf -encoding utf-8
	fileevent $fd readable [list remote_tags::read_output $fd]
}

proc remote_tags::read_output {channel} {
	variable w
	variable fd
	variable buffer
	variable remote
	if {$channel ne $fd} { catch {close $channel}; return }
	append buffer [::read $channel]
	if {![eof $channel]} return
	fconfigure $channel -blocking 1
	set failed [catch {close $channel} err]
	set fd {}
	if {![winfo exists $w]} return
	$w.top.load configure -state normal
	if {$failed} {
		set_status [mc "Unable to load remote tags."]
		error_popup [strcat [mc "Unable to load remote tags"] ":\n\n" [string trim "$buffer\n$err"]]
		return
	}
	set tags {}
	foreach line [split $buffer "\n"] {
		if {[regexp {^[[:xdigit:]]+\trefs/tags/(.+)$} $line -> tag]} { lappend tags $tag }
	}
	foreach tag [lsort -dictionary $tags] { $w.lists.remote.l insert end $tag }
	set_status [mc "%d tag(s) on %s." [llength $tags] $remote]
}

proc remote_tags::selected {list} {
	set index [$list curselection]
	if {[llength $index] != 1} { return {} }
	return [$list get [lindex $index 0]]
}

proc remote_tags::push_selected {} {
	variable w
	variable remote
	set tag [selected $w.lists.local.l]
	if {$tag eq {}} {
		error_popup [mc "Select a local tag to push."]
		return
	}
	if {$remote eq {} || ![same_repository]} return
	if {[ask_popup [mc "Push tag %s to remote %s?\n\nAn existing remote tag with the same name is not replaced." $tag $remote]] ne {yes}} return
	set cons [console::new \
		[mc "push %s" $remote] \
		[mc "Pushing tag %s to %s" $tag $remote]]
	console::exec $cons [list git push $remote "refs/tags/$tag:refs/tags/$tag"]
	invalidate [mc "Remote tags changed. Click Load Remote Tags to refresh."]
}

proc remote_tags::delete_selected {} {
	variable w
	variable remote
	set tag [selected $w.lists.remote.l]
	if {$tag eq {}} {
		error_popup [mc "Select a remote tag to delete."]
		return
	}
	if {$remote eq {} || ![same_repository]} return
	if {[ask_popup [mc "Delete tag %s from remote %s?\n\nLocal tags and branches are not changed." $tag $remote]] ne {yes}} return
	set cons [console::new \
		[mc "push %s" $remote] \
		[mc "Deleting tag %s from %s" $tag $remote]]
	console::exec $cons [list git push $remote ":refs/tags/$tag"]
	invalidate [mc "Remote tags changed. Click Load Remote Tags to refresh."]
}
