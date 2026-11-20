# Copilot session: 8ce95b3d-9b84-4c57-a25a-00240dee33d9; title: git-gui Rust rewrite live testing
#
# Drives the egui frontend through its opt-in automation inbox without
# focusing the window. Dot-source this file, then:
#
#   $gui = Start-GitGuiAutomation -Repository C:\path\to\scratch-repo
#   Invoke-GitGuiCommand $gui @{ type = 'key'; key = 'R'; ctrl = $true }
#   (Get-GitGuiState $gui).app.rescans
#   Stop-GitGuiAutomation $gui
#
# Commands: key (key, ctrl, shift, alt), text (text), paste (text), copy, cut,
# click (x, y, screen_pixels), window_focus (focused). See README.md.

$script:GitGuiExe = Join-Path $PSScriptRoot '..\target\debug\git-gui-rust-egui.exe'

function Start-GitGuiAutomation {
    param(
        [string[]] $Repository = @(),
        [string] $Directory = (Join-Path ([IO.Path]::GetTempPath()) "git-gui-rust-automation-$([guid]::NewGuid().ToString('N'))"),
        [string] $Exe = $script:GitGuiExe,
        # By default the instance gets its own APPDATA so the saved tab session is untouched.
        [switch] $SharedSession
    )
    New-Item -ItemType Directory -Force -Path (Join-Path $Directory 'inbox') | Out-Null
    $saved = @{ automation = $env:GIT_GUI_RUST_AUTOMATION_DIR; appdata = $env:APPDATA }
    try {
        $env:GIT_GUI_RUST_AUTOMATION_DIR = $Directory
        if (-not $SharedSession) {
            $env:APPDATA = Join-Path $Directory 'appdata'
            New-Item -ItemType Directory -Force -Path $env:APPDATA | Out-Null
        }
        $startArguments = @{ FilePath = (Resolve-Path $Exe).Path; PassThru = $true }
        if ($Repository.Count -gt 0) {
            $startArguments.ArgumentList = $Repository | ForEach-Object { '"{0}"' -f $_ }
        }
        $process = Start-Process @startArguments
    }
    finally {
        $env:GIT_GUI_RUST_AUTOMATION_DIR = $saved.automation
        $env:APPDATA = $saved.appdata
    }
    $gui = [pscustomobject]@{ Directory = $Directory; Process = $process; Sequence = 0 }
    Wait-GitGuiState $gui { param($state) -not ($state.app.tabs | Where-Object operation_running) } | Out-Null
    $gui
}

function Get-GitGuiState {
    param([Parameter(Mandatory)] $Gui)
    $path = Join-Path $Gui.Directory 'state.json'
    for ($attempt = 0; $attempt -lt 20; $attempt++) {
        try { return Get-Content -Raw -LiteralPath $path -ErrorAction Stop | ConvertFrom-Json }
        catch { Start-Sleep -Milliseconds 50 }
    }
    $null
}

function Wait-GitGuiState {
    param(
        [Parameter(Mandatory)] $Gui,
        [Parameter(Mandatory)] [scriptblock] $Condition,
        [int] $TimeoutSeconds = 20
    )
    $deadline = (Get-Date).AddSeconds($TimeoutSeconds)
    while ((Get-Date) -lt $deadline) {
        if ($Gui.Process.HasExited) { throw "git-gui-rust-egui exited with code $($Gui.Process.ExitCode)." }
        $state = Get-GitGuiState $Gui
        if ($state -and (& $Condition $state)) { return $state }
        Start-Sleep -Milliseconds 100
    }
    throw "Timed out waiting for git-gui-rust-egui automation state."
}

function Send-GitGuiCommand {
    [CmdletBinding(PositionalBinding = $false)]
    param(
        [Parameter(Mandatory, Position = 0)] $Gui,
        [Parameter(Mandatory, ValueFromRemainingArguments)] [object[]] $Command
    )
    $Gui.Sequence++
    $name = '{0:D20}-{1:D6}' -f [DateTime]::UtcNow.Ticks, $Gui.Sequence
    $inbox = Join-Path $Gui.Directory 'inbox'
    $temporary = Join-Path $inbox "$name.tmp"
    # serde_json rejects a byte-order mark, so write UTF-8 without one.
    [IO.File]::WriteAllText($temporary, (ConvertTo-Json -InputObject @($Command) -Depth 5 -Compress))
    Rename-Item -LiteralPath $temporary -NewName "$name.json"
}

# Sends commands, then waits until they are replayed and Git work is idle.
function Invoke-GitGuiCommand {
    [CmdletBinding(PositionalBinding = $false)]
    param(
        [Parameter(Mandatory, Position = 0)] $Gui,
        [Parameter(Mandatory, ValueFromRemainingArguments)] [object[]] $Command,
        [int] $TimeoutSeconds = 20
    )
    $target = (Get-GitGuiState $Gui).processed_commands + $Command.Count
    Send-GitGuiCommand -Gui $Gui -Command $Command
    Wait-GitGuiState $Gui -TimeoutSeconds $TimeoutSeconds {
        param($state)
        $state.processed_commands -ge $target -and $state.pending_steps -eq 0 -and
            -not ($state.app.tabs | Where-Object operation_running)
    }.GetNewClosure()
}

function Stop-GitGuiAutomation {
    param([Parameter(Mandatory)] $Gui, [switch] $KeepDirectory)
    if (-not $Gui.Process.HasExited) {
        $Gui.Process.CloseMainWindow() | Out-Null
        if (-not $Gui.Process.WaitForExit(5000)) { Stop-Process -Id $Gui.Process.Id }
    }
    if (-not $KeepDirectory) { Remove-Item -LiteralPath $Gui.Directory -Recurse -Force }
}
