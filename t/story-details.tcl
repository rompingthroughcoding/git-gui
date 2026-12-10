# Copilot session: fe191e83-fcaf-45a1-aee2-865fe2592e65; title: Story tab grouping
proc encoded {text} { return [binary encode base64 -maxlen 0 [encoding convertto utf-8 $text]] }
if {[lindex $argv 0] eq "--worker"} {
	set id [lindex $argv 1]
	switch -- $id {
	2 {
		puts error
		puts [encoded "ADO sign-in required"]
		exit 1
	}
	3 { puts malformed; exit 0 }
	4 { after 200 }
	}
	puts ok
	puts [encoded "Example story $id"]
	puts [encoded "Description with \u00e9 and <literal> text.\n\nAcceptance criteria\nDo not evaluate \[exit\]."]
	puts [encoded "https://dev.azure.com/example/_workitems/edit/$id"]
	exit 0
}

package require Tk
wm withdraw .
set checks 0
proc check {condition message} {
	if {![uplevel 1 [list expr $condition]]} { error $message }
	incr ::checks
}
proc mc {text args} { return [format $text {*}$args] }
proc is_Windows {} { return [expr {$::tcl_platform(platform) eq "windows"}] }
proc sanitize_command_line {command index} { return $command }
proc _which {command} { return [lindex [auto_execok $command] 0] }
proc get_global_config {name} {
	if {[info exists ::global_config($name)]} { return $::global_config($name) }
	return {}
}
proc repo_tab_story {tab} { return $::stories($tab) }
proc repo_tab_show_tooltip {tab} { incr ::tooltip_updates }
proc repo_tooltip_bind {widget text} {}
proc repo_tab_hide_tooltip {} {}
proc start_browser {url} { set ::opened_url $url }
set worker_file [file normalize [info script]]
set oguilib [file normalize [file join [file dirname [info script]] .. lib]]
source [file join $oguilib story.tcl]
source [file join $oguilib option.tcl]
rename ado_story_command real_ado_story_command
proc ado_story_command {key} {
	incr ::launches
	return [list [info nameofexecutable] $::worker_file --worker [lindex $key 1]]
}
proc await_lookup {tab} {
	set key [ado_story_key $tab]
	set timeout [expr {[lindex $::argv 0] eq "--live" ? 110000 : 10000}]
	set deadline [expr {[clock milliseconds] + $timeout}]
	while {[dict get $::ado_story_cache($key) state] eq "loading"} {
		if {[clock milliseconds] > $deadline} { error "Story lookup did not finish" }
		update
		after 10
	}
}
font create font_ui -family {Segoe UI} -size 10
set launches 0
set tooltip_updates 0
set repo_tab_hover {}
set opened_url {}
ttk::notebook .repotabs
foreach name {one two none fail malformed slow} id {1 1 {} 2 3 4} {
	set tab .repotabs.$name
	ttk::frame $tab
	.repotabs add $tab
	ttk::frame $tab.header
	pack $tab.header
	set stories($tab) $id
	set repo_tab_family($tab) {}
}
set failed 0
if {[lindex $argv 0] eq "--live"} {
	rename ado_story_command {}
	rename real_ado_story_command ado_story_command
	set stories(.repotabs.one) [lindex $argv 1]
	try {
		check {[regexp {^[1-9][0-9]*$} $stories(.repotabs.one)]} {Valid live story ID}
		ado_story_build .repotabs.one
		await_lookup .repotabs.one
		set result $ado_story_cache([ado_story_key .repotabs.one])
		if {[dict get $result state] eq "error"} { error [dict get $result message] }
		check {[dict get $result state] eq "ready"} {Live lookup completes asynchronously}
		check {[dict get $result title] ne {}} {Live story has title}
		check {[dict get $result description] ne {}} {Live story has description}
		check {[string first [dict get $result title] [.repotabs.one.story.title cget -text]] >= 0} {Live title appears inside tab}
		check {[string first [dict get $result title] [ado_story_tooltip .repotabs.one]] >= 0} {Live title appears in tooltip}
		set compact [regsub -all {\n[ \t\r]*\n([ \t\r]*\n)*} [dict get $result description] "\n"]
		check {[.repotabs.one.story_details.text get 1.0 end-1c] eq $compact} {Full live description is displayed without blank lines}
		ado_story_open .repotabs.one
		check {$opened_url eq [dict get $result url]} {Live story link opens its ADO card}
		puts "PASS: $checks live ADO story checks"
	} on error {message options} {
		puts stderr [dict get $options -errorinfo]
		set failed 1
	} finally { destroy . }
	exit $failed
}
try {
	check {[catch {ado_story_parse {}} message] &&
		$message eq "Story lookup helper returned no output."} {Empty helper output has explicit diagnostic}
	check {[dict get [ado_story_parse {launcher-error: Failed to launch PowerShell}] message] eq
		"launcher-error: Failed to launch PowerShell"} {Launcher failure is shown explicitly}
	set one .repotabs.one
	set two .repotabs.two
	ado_story_build $one
	ado_story_build $two
	ado_story_build .repotabs.none
	check {[string match {*Loading*} [$one.story.title cget -text]]} {Loading status is visible}
	check {[$one.story.refresh cget -state] eq "disabled"} {Refresh disabled while loading}
	check {[winfo manager .repotabs.none.story] eq {}} {No story consumes no header space}
	check {[llength $ado_story_queue] == 1} {Same story deduplicated across repositories}
	set repo_tab_hover $one
	await_lookup $one
	check {$launches == 1} {Only one subprocess for shared story}
	check {$tooltip_updates > 0} {Hovered tab is refreshed on completion}
	check {[$one.story.title cget -text] eq "Story: 1 - Example story 1"} {Story title shown inside tab}
	check {[$two.story.title cget -text] eq [$one.story.title cget -text]} {All matching headers updated}
	check {[$one.story.title cget -cursor] eq "hand2"} {Ready title is clickable}
	check {[$one.story.refresh cget -state] eq "normal"} {Refresh enabled after completion}
	check {[string match {*Description with*} [ado_story_tooltip $one]]} {Tooltip includes description}
	check {[string first "\u00e9" [ado_story_tooltip $one]] >= 0} {UTF-8 description survives subprocess}
	check {[string match {*Do not evaluate*} [$one.story_details.text get 1.0 end]]} {Description rendered as text, not Tcl code}
	check {[$one.story_details.text get 1.0 end-1c] eq "Description with \u00e9 and <literal> text.\nAcceptance criteria\nDo not evaluate \[exit\]."} {Blank lines removed from story details without joining content}
	check {[string match "*\n\nAcceptance criteria*" [dict get $ado_story_cache([ado_story_key $one]) description]]} {Original story content remains cached}
	check {[$one.story_details.text cget -state] eq "disabled"} {Details are read-only}
	check {[winfo manager $one.story_details] eq {}} {Long description collapsed by default}
	$one.story.details invoke
	check {[winfo manager $one.story_details] eq "pack"} {Details button expands description}
	check {[lsearch -exact [pack slaves $one] $one.story_details] >
		[lsearch -exact [pack slaves $one] $one.header]} {Details appear below the header}
	$one.story.details invoke
	check {[winfo manager $one.story_details] eq {}} {Details button collapses description}
	ado_story_open $one
	check {$opened_url eq "https://dev.azure.com/example/_workitems/edit/1"} {Story title opens correct ADO card}
	ado_story_render $one
	update
	check {$launches == 1} {Session cache avoids repeated fetches}
	$one.story.refresh invoke
	await_lookup $one
	check {$launches == 2} {Refresh performs a new lookup}
	set key [ado_story_key $one]
	dict set ado_story_cache($key) description "First\n \t\n\nSecond\nThird"
	ado_story_render $one
	check {[$one.story_details.text get 1.0 end-1c] eq "First\nSecond\nThird"} {Multiple whitespace-only lines compact without changing single line breaks}
	dict set ado_story_cache($key) description [string repeat x 1000]
	check {[string length [lindex [split [ado_story_tooltip $one] "\n"] end]] == 600} {Tooltip preview capped at 600 characters}
	check {[dict get $ado_story_cache($key) description] eq [string repeat x 1000]} {Preview does not truncate stored details}

	foreach tab {.repotabs.fail .repotabs.malformed .repotabs.slow} { ado_story_build $tab }
	set heartbeat 0
	after 30 { set ::heartbeat 1 }
	await_lookup .repotabs.slow
	check {$heartbeat == 1} {UI timers run during background fetch}
	set fail_key [ado_story_key .repotabs.fail]
	check {[dict get $ado_story_cache($fail_key) state] eq "error"} {Lookup failure is not treated as success}
	check {[string match {*Unavailable*} [.repotabs.fail.story.title cget -text]]} {Failure status shown inside tab}
	check {[string match {*sign-in required*} [ado_story_tooltip .repotabs.fail]]} {Failure explanation in tooltip}
	check {[string match {*sign-in required*} [.repotabs.fail.story_details.text get 1.0 end]]} {Failure explanation in details}
	set malformed_key [ado_story_key .repotabs.malformed]
	check {[dict get $ado_story_cache($malformed_key) state] eq "error"} {Malformed protocol rejected}
	set prior $launches
	ado_story_render .repotabs.fail
	update
	check {$launches == $prior} {Failure does not cause retry storm}
	.repotabs.fail.story.refresh invoke
	await_lookup .repotabs.fail
	check {$launches == $prior + 1} {Failed lookup can be retried explicitly}
	set stories($one) {}
	ado_story_render $one
	check {[winfo manager $one.story] eq {} &&
		[winfo manager $one.story_details] eq {}} {Removing story hides header and details}
	set stories($one) 1
	set global_config(gui.adoorganization) https://dev.azure.com/another
	ado_story_render $one
	await_lookup $one
	check {[winfo manager $one.story] eq "grid"} {Restoring story shows header again}
	check {$launches == $prior + 1} {Removed path override is ignored}
	check {[dict get $ado_story_cache($key) title] eq "Example story 1"} {Existing metadata remains cached}
	check {[catch {ado_story_parse "ok\n%%%\n\n[encoded https://example.invalid]"}]} {Invalid base64 or untrusted link rejected}
	check {[catch {ado_story_parse "ok\n[encoded title]\n\n[encoded javascript:bad]"}]} {Only ADO HTTPS links accepted}
	set repo_tab_hover {}
	ttk::frame .repotabs.closed
	.repotabs add .repotabs.closed
	ttk::frame .repotabs.closed.header
	pack .repotabs.closed.header
	set stories(.repotabs.closed) 4
	set repo_tab_family(.repotabs.closed) {}
	ado_story_build .repotabs.closed
	.repotabs forget .repotabs.closed
	destroy .repotabs.closed
	unset repo_tab_family(.repotabs.closed)
	set stories($one) 4
	await_lookup $one
	check {[dict get $ado_story_cache([ado_story_key $one]) state] eq "ready"} {Closing tab during fetch does not break completion}
	set deadline [expr {[clock milliseconds] + 10000}]
	while {$ado_story_channel ne {} || [llength $ado_story_queue] > 0} {
		if {[clock milliseconds] > $deadline} { error "Story queue did not drain" }
		update
		after 10
	}
} on error {message options} {
	puts stderr [dict get $options -errorinfo]
	set failed 1
} finally {
	foreach timer [after info] { after cancel $timer }
	destroy .
}
if {!$failed} { puts "PASS: $checks story metadata checks" }
exit $failed
