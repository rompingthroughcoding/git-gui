# Copilot session: fe191e83-fcaf-45a1-aee2-865fe2592e65; title: Story tab grouping
# Story metadata is shared across tabs, but never changes repository contexts.
array set ado_story_cache {}
set ado_story_queue {}
set ado_story_channel {}

proc ado_story_key {tab} {
	return [list {} [repo_tab_story $tab]]
}

proc ado_story_command {key} {
	global oguilib
	if {[is_Windows]} {
		return [list cscript.exe //nologo [file join $oguilib win32_story.js] \
			[_which powershell.exe] [file join $oguilib story-details.ps1] \
			[lindex $key 1] [lindex $key 0]]
	}
	set shell pwsh
	set command [list $shell -NoLogo -NoProfile -NonInteractive -File \
		[file join $oguilib story-details.ps1] -Story [lindex $key 1]]
	if {[lindex $key 0] ne {}} { lappend command -Organization [lindex $key 0] }
	return $command
}

proc ado_story_request {tab {refresh 0}} {
	global ado_story_cache ado_story_queue
	set key [ado_story_key $tab]
	if {[lindex $key 1] eq {}} return
	if {[info exists ado_story_cache($key)]} {
		set state [dict get $ado_story_cache($key) state]
		if {$state eq "loading" || !$refresh} return
	}
	set ado_story_cache($key) [dict create state loading]
	lappend ado_story_queue $key
	after idle ado_story_next
}

proc ado_story_next {} {
	global ado_story_queue ado_story_channel ado_story_buffer ado_story_key_active
	if {$ado_story_channel ne {} || [llength $ado_story_queue] == 0} return
	set ado_story_key_active [lindex $ado_story_queue 0]
	set ado_story_queue [lrange $ado_story_queue 1 end]
	if {[catch {
		set command [ado_story_command $ado_story_key_active]
		if {[is_Windows]} { set command [sanitize_command_line $command 0] }
		lappend command 2>@1
		set ado_story_channel [open [linsert $command 0 |] r]
		fconfigure $ado_story_channel -blocking 0 -encoding utf-8 -translation auto
	} message]} {
		set ado_story_channel {}
		ado_story_complete [dict create state error message $message]
		return
	}
	set ado_story_buffer {}
	fileevent $ado_story_channel readable ado_story_read
}

proc ado_story_read {} {
	global ado_story_channel ado_story_buffer
	if {[catch {append ado_story_buffer [read $ado_story_channel]} message]} {
		fileevent $ado_story_channel readable {}
		catch {close $ado_story_channel}
		set ado_story_channel {}
		ado_story_complete [dict create state error message $message]
		return
	}
	if {![eof $ado_story_channel]} return
	fileevent $ado_story_channel readable {}
	set failed [catch {close $ado_story_channel} message]
	set ado_story_channel {}
	if {[catch {set result [ado_story_parse $ado_story_buffer]} parse_error]} {
		if {!$failed} { set message $parse_error }
		set result [dict create state error message $message]
	} elseif {$failed && [dict get $result state] eq "ready"} {
		set result [dict create state error message $message]
	}
	ado_story_complete $result
}

proc ado_story_parse {output} {
	if {$output eq {}} { error "Story lookup helper returned no output." }
	if {[string match "launcher-error: *" $output]} {
		return [dict create state error message [string trim $output]]
	}
	set lines [split [string trimright $output "\r\n"] "\n"]
	set status [string trim [lindex $lines 0]]
	if {$status eq "error" && [llength $lines] == 2} {
		return [dict create state error message [encoding convertfrom utf-8 \
			[binary decode base64 -strict [string trim [lindex $lines 1]]]]]
	}
	if {$status ne "ok" || [llength $lines] != 4} { error "Invalid story lookup response" }
	set result [dict create state ready]
	foreach field {title description url} line [lrange $lines 1 end] {
		dict set result $field [encoding convertfrom utf-8 [binary decode base64 -strict [string trim $line]]]
	}
	if {[dict get $result title] eq {} ||
		![regexp {^https://(dev\.azure\.com/[A-Za-z0-9_-]+|[A-Za-z0-9-]+\.visualstudio\.com)/_workitems/edit/[1-9][0-9]*$} \
			[dict get $result url]]} { error "Invalid story lookup response" }
	return $result
}

proc ado_story_complete {result} {
	global ado_story_cache ado_story_key_active repo_tab_family repo_tab_hover
	set ado_story_cache($ado_story_key_active) $result
	foreach tab [array names repo_tab_family] {
		if {[winfo exists $tab.story]} { ado_story_render $tab }
	}
	if {$repo_tab_hover ne {} && [info exists repo_tab_family($repo_tab_hover)]} {
		repo_tab_show_tooltip $repo_tab_hover
	}
	after idle ado_story_next
}

proc ado_story_refresh {tab} {
	ado_story_request $tab 1
	ado_story_render $tab
}

proc ado_story_summary {tab} {
	global ado_story_cache
	set key [ado_story_key $tab]
	set story [lindex $key 1]
	if {$story eq {}} { return {} }
	set prefix [mc "Story: %s" $story]
	if {![info exists ado_story_cache($key)]} { return "$prefix - [mc "Loading..."]" }
	set result $ado_story_cache($key)
	switch -- [dict get $result state] {
	ready { return "$prefix - [dict get $result title]" }
	error { return "$prefix - [mc "Unavailable (Details / Refresh)"]" }
	}
	return "$prefix - [mc "Loading..."]"
}

proc ado_story_tooltip {tab} {
	global ado_story_cache
	set text [ado_story_summary $tab]
	if {$text eq {}} { return {} }
	set key [ado_story_key $tab]
	if {![info exists ado_story_cache($key)]} { return $text }
	set result $ado_story_cache($key)
	if {[dict get $result state] eq "ready"} {
		set description [dict get $result description]
		if {[string length $description] > 600} {
			set description "[string range $description 0 596]..."
		}
		if {$description ne {}} { append text "\n\n$description" }
	} elseif {[dict get $result state] eq "error"} {
		append text "\n" [dict get $result message]
	}
	return $text
}

proc ado_story_show_title_tooltip {tab} {
	global ado_story_cache
	if {![winfo exists $tab.story.title]} return
	set text [ado_story_summary $tab]
	set key [ado_story_key $tab]
	if {[info exists ado_story_cache($key)] &&
		[dict get $ado_story_cache($key) state] eq "ready"} {
		append text "\n" [mc "Click to open this work item in Azure DevOps."]
	}
	repo_tab_present_tooltip $text
}

proc ado_story_title_tooltip {tab} {
	global repo_tab_hover_timer
	repo_tab_hide_tooltip
	set repo_tab_hover_timer [after 600 [list ado_story_show_title_tooltip $tab]]
}

proc ado_story_build {tab} {
	ttk::frame $tab.story
	ttk::label $tab.story.title -anchor w -width 1
	bind $tab.story.title <Button-1> "repo_tab_hide_tooltip; [list ado_story_open $tab]"
	bind $tab.story.title <Enter> [list ado_story_title_tooltip $tab]
	bind $tab.story.title <Leave> repo_tab_hide_tooltip
	bind $tab.story.title <Destroy> +repo_tab_hide_tooltip
	ttk::button $tab.story.details -text [mc "Details"] -style Toolbutton \
		-command [list ado_story_toggle $tab]
	ttk::button $tab.story.refresh -text [mc "Refresh"] -style Toolbutton \
		-command [list ado_story_refresh $tab]
	repo_tooltip_bind $tab.story.details [mc "Show or hide the story description and acceptance criteria."]
	repo_tooltip_bind $tab.story.refresh [mc "Fetch updated story information."]
	pack $tab.story.refresh $tab.story.details -side right
	pack $tab.story.title -side left -fill x -expand 1
	ttk::frame $tab.story_details
	text $tab.story_details.text -height 7 -width 1 -wrap word -state disabled \
		-font font_ui -yscrollcommand [list $tab.story_details.scroll set]
	ttk::scrollbar $tab.story_details.scroll -command [list $tab.story_details.text yview]
	pack $tab.story_details.scroll -side right -fill y
	pack $tab.story_details.text -fill both -expand 1
	ado_story_render $tab
}

proc ado_story_render {tab} {
	global ado_story_cache
	set key [ado_story_key $tab]
	if {[lindex $key 1] eq {}} {
		grid remove $tab.story
		pack forget $tab.story_details
		return
	}
	ado_story_request $tab
	grid $tab.story -in $tab.header -row 0 -column 2 -sticky ew -padx {8 0}
	$tab.story.title configure -text [ado_story_summary $tab] -cursor {}
	set details [mc "Loading story information..."]
	set loading 1
	if {[info exists ado_story_cache($key)]} {
		set result $ado_story_cache($key)
		switch -- [dict get $result state] {
		ready {
			set loading 0
			set details [dict get $result description]
			if {$details eq {}} { set details [mc "No description or acceptance criteria."] }
			regsub -all {\n[ \t\r]*\n([ \t\r]*\n)*} $details "\n" details
			$tab.story.title configure -cursor hand2
		}
		error {
			set loading 0
			set details [dict get $result message]
		}
		}
	}
	$tab.story.refresh configure -state [expr {$loading ? "disabled" : "normal"}]
	if {[$tab.story_details.text get 1.0 end-1c] ne $details} {
		$tab.story_details.text configure -state normal
		$tab.story_details.text delete 1.0 end
		$tab.story_details.text insert 1.0 $details
		$tab.story_details.text configure -state disabled
	}
}

proc ado_story_toggle {tab} {
	if {[winfo manager $tab.story_details] eq {}} {
		pack $tab.story_details -after $tab.header -side top -fill x -padx 5 -pady 3
	} else {
		pack forget $tab.story_details
	}
}

proc ado_story_open {tab} {
	global ado_story_cache
	set key [ado_story_key $tab]
	if {[info exists ado_story_cache($key)] &&
		[dict get $ado_story_cache($key) state] eq "ready"} {
		start_browser [dict get $ado_story_cache($key) url]
	}
}

proc ado_story_stop {} {
	global ado_story_channel ado_story_queue
	set ado_story_queue {}
	if {$ado_story_channel eq {}} return
	fileevent $ado_story_channel readable {}
	foreach process [pid $ado_story_channel] {
		if {[is_Windows]} {
			set command [list taskkill /PID $process /T /F]
		} else {
			set command [list kill -TERM $process]
		}
		if {[catch {exec {*}$command} message]} {
			puts stderr "Unable to stop story lookup process $process: $message"
		}
	}
	# Terminating the worker is expected to make closing its pipe report an error.
	catch {close $ado_story_channel}
	set ado_story_channel {}
}

bind . <Destroy> {+if {"%W" eq "."} {ado_story_stop}}
