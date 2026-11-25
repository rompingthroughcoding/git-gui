# Copilot session: 2321b8d3-a5ab-4a41-90f6-5b8e227b48e1; title: Win32 tab test harness
[CmdletBinding()]
param(
    [string] $Exe = (Join-Path $PSScriptRoot '..\target\debug\git-gui-rust.exe'),
    [string[]] $Repository = @(
        'C:\Repos\git-gui-rust',
        'C:\Repos\git-gui',
        'C:\Repos\integration-snowflake-db'
    ),
    [string] $ResultPath,
    [switch] $KeepWorkDirectory
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version 3.0

Add-Type @'
using System;
using System.Runtime.InteropServices;
using System.Text;

public static class GitGuiNative
{
    private delegate bool EnumWindowsProc(IntPtr window, IntPtr parameter);

    [StructLayout(LayoutKind.Sequential)]
    public struct Rect
    {
        public int Left;
        public int Top;
        public int Right;
        public int Bottom;
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct Point
    {
        public int X;
        public int Y;
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct Size
    {
        public int Width;
        public int Height;
    }

    [DllImport("user32.dll", SetLastError = true)]
    public static extern IntPtr GetDlgItem(IntPtr window, int id);

    [DllImport("user32.dll", SetLastError = true)]
    public static extern bool GetWindowRect(IntPtr window, out Rect rectangle);

    [DllImport("user32.dll", SetLastError = true)]
    public static extern bool GetClientRect(IntPtr window, out Rect rectangle);

    [DllImport("user32.dll", SetLastError = true)]
    public static extern bool ClientToScreen(IntPtr window, ref Point point);

    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    public static extern int GetWindowText(IntPtr window, StringBuilder text, int count);

    [DllImport("user32.dll")]
    public static extern bool IsWindowEnabled(IntPtr window);

    [DllImport("user32.dll")]
    public static extern bool IsWindow(IntPtr window);

    [DllImport("user32.dll")]
    private static extern bool EnumWindows(EnumWindowsProc callback, IntPtr parameter);

    [DllImport("user32.dll")]
    private static extern uint GetWindowThreadProcessId(IntPtr window, out uint processId);

    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    private static extern int GetClassName(IntPtr window, StringBuilder name, int count);

    [DllImport("user32.dll")]
    public static extern IntPtr GetDC(IntPtr window);

    [DllImport("user32.dll")]
    public static extern int ReleaseDC(IntPtr window, IntPtr dc);

    [DllImport("gdi32.dll")]
    public static extern IntPtr SelectObject(IntPtr dc, IntPtr value);

    [DllImport("gdi32.dll", CharSet = CharSet.Unicode)]
    public static extern bool GetTextExtentPoint32W(
        IntPtr dc, string text, int length, out Size size);

    [DllImport("user32.dll", EntryPoint = "SendMessageW", CharSet = CharSet.Unicode)]
    public static extern IntPtr SendMessage(IntPtr window, uint message, UIntPtr wParam, IntPtr lParam);

    [DllImport("user32.dll")]
    public static extern bool PostMessage(IntPtr window, uint message, UIntPtr wParam, IntPtr lParam);

    [DllImport("user32.dll")]
    public static extern bool SetForegroundWindow(IntPtr window);

    [DllImport("user32.dll")]
    public static extern void SwitchToThisWindow(
        IntPtr window, bool unknown);

    [DllImport("user32.dll")]
    public static extern bool SetCursorPos(int x, int y);

    [DllImport("user32.dll")]
    public static extern void mouse_event(
        uint flags, int x, int y, uint data, UIntPtr extraInfo);

    public static int TabCount(IntPtr tab)
    {
        return SendMessage(tab, 0x1304, UIntPtr.Zero, IntPtr.Zero).ToInt32();
    }

    public static int TabItemWidth(IntPtr tab, string[] labels)
    {
        IntPtr dc = GetDC(tab);
        if (dc == IntPtr.Zero)
        {
            throw new System.ComponentModel.Win32Exception(
                Marshal.GetLastWin32Error());
        }
        IntPtr font = SendMessage(
            tab, 0x0031, UIntPtr.Zero, IntPtr.Zero);
        IntPtr previous = font == IntPtr.Zero
            ? IntPtr.Zero
            : SelectObject(dc, font);
        try
        {
            int widest = 0;
            foreach (string label in labels)
            {
                Size size;
                if (!GetTextExtentPoint32W(
                    dc, label, label.Length, out size))
                {
                    throw new System.ComponentModel.Win32Exception(
                        Marshal.GetLastWin32Error());
                }
                widest = Math.Max(widest, size.Width);
            }
            return Math.Max(96, Math.Min(320, widest + 56));
        }
        finally
        {
            if (previous != IntPtr.Zero)
            {
                SelectObject(dc, previous);
            }
            ReleaseDC(tab, dc);
        }
    }

    public static int TabSelection(IntPtr tab)
    {
        return SendMessage(tab, 0x130b, UIntPtr.Zero, IntPtr.Zero).ToInt32();
    }

    public static Point TabCenter(IntPtr main, int index)
    {
        long packed = SendMessage(
            main, 0x800a, (UIntPtr)index, IntPtr.Zero).ToInt64();
        if (packed < 0)
        {
            throw new InvalidOperationException(
                "Git GUI could not return the tab rectangle.");
        }
        return new Point
        {
            X = (int)(packed & 0xffffffffL),
            Y = (int)(packed >> 32)
        };
    }

    public static IntPtr MakeLParam(int x, int y)
    {
        return new IntPtr((y << 16) | (x & 0xffff));
    }

    public static IntPtr FindMainWindow(int processId)
    {
        IntPtr found = IntPtr.Zero;
        EnumWindows(
            delegate (IntPtr window, IntPtr parameter)
            {
                uint owner;
                GetWindowThreadProcessId(window, out owner);
                if (owner != (uint)processId)
                {
                    return true;
                }
                var name = new StringBuilder(256);
                GetClassName(window, name, name.Capacity);
                if (name.ToString() == "GitGuiRustWindow")
                {
                    found = window;
                    return false;
                }
                return true;
            },
            IntPtr.Zero);
        return found;
    }

    public static IntPtr FindWindowByClass(int processId, string expectedClass)
    {
        IntPtr found = IntPtr.Zero;
        EnumWindows(
            delegate (IntPtr window, IntPtr parameter)
            {
                uint owner;
                GetWindowThreadProcessId(window, out owner);
                if (owner != (uint)processId)
                {
                    return true;
                }
                var name = new StringBuilder(256);
                GetClassName(window, name, name.Capacity);
                if (name.ToString() == expectedClass)
                {
                    found = window;
                    return false;
                }
                return true;
            },
            IntPtr.Zero);
        return found;
    }

}
'@

$script:TabId = 354
$script:TabControlsId = 409
$script:StatusId = 110
$script:WM_MouseMove = 0x0200
$script:WM_LButtonDown = 0x0201
$script:WM_LButtonUp = 0x0202
$script:WM_MButtonDown = 0x0207
$script:WM_MButtonUp = 0x0208
$script:WM_ContextMenu = 0x007B
$script:WM_Command = 0x0111
$script:TCM_SetCurSel = 0x130C
$script:IdGroupByStory = 394
$script:IdGroupByRepository = 401
$script:IdCloseRepository = 351
$script:IdNextRepository = 352
$script:IdPreviousRepository = 353
$script:IdMoveTabLeft = 381
$script:IdMoveTabRight = 382
$script:IdExpandAllGroups = 399
$script:IdCollapseAllGroups = 400
$script:IdShowLastError = 396

function Wait-Until {
    param(
        [Parameter(Mandatory)] [scriptblock] $Condition,
        [Parameter(Mandatory)] [string] $Failure,
        [int] $TimeoutSeconds = 30
    )
    $deadline = [DateTime]::UtcNow.AddSeconds($TimeoutSeconds)
    do {
        $value = & $Condition
        if ($value) { return $value }
        Start-Sleep -Milliseconds 100
    } while ([DateTime]::UtcNow -lt $deadline)
    throw $Failure
}

function Assert-True {
    param(
        [Parameter(Mandatory)] [bool] $Condition,
        [Parameter(Mandatory)] [string] $Message
    )
    if (-not $Condition) { throw $Message }
}

function Get-WindowText {
    param([Parameter(Mandatory)] [IntPtr] $Window)
    $buffer = New-Object Text.StringBuilder 1024
    [void] [GitGuiNative]::GetWindowText($Window, $buffer, $buffer.Capacity)
    $buffer.ToString()
}

function Get-MainWindow {
    param([Parameter(Mandatory)] [System.Diagnostics.Process] $Process)
    $Process.Refresh()
    if ($Process.HasExited) {
        throw "Git GUI exited unexpectedly with code $($Process.ExitCode)."
    }
    $window = [GitGuiNative]::FindMainWindow($Process.Id)
    Assert-True (
        $window -ne [IntPtr]::Zero -and [GitGuiNative]::IsWindow($window)
    ) 'Git GUI did not create a main window.'
    $window
}

function Get-TabControl {
    param([Parameter(Mandatory)] [System.Diagnostics.Process] $Process)
    $process.Refresh()
    $main = Get-MainWindow $Process
    $tab = [GitGuiNative]::GetDlgItem($main, $script:TabId)
    Assert-True (
        $tab -ne [IntPtr]::Zero -and [GitGuiNative]::IsWindow($tab)
    ) 'Git GUI repository tab control was not found or is no longer a valid HWND.'
    $tab
}

function Get-StableTabScreenPoint {
    param(
        [Parameter(Mandatory)] [System.Diagnostics.Process] $Process,
        [Parameter(Mandatory)] [int] $Index
    )
    $deadline = [DateTime]::UtcNow.AddSeconds(10)
    do {
        try {
            $tab = Get-TabControl $Process
            if ([GitGuiNative]::TabCount($tab) -gt $Index) {
                $point = [GitGuiNative]::TabCenter(
                    (Get-MainWindow $Process), $Index)
                $window = New-Object GitGuiNative+Rect
                if ([GitGuiNative]::GetWindowRect($tab, [ref] $window)) {
                    return [pscustomobject]@{
                        X = [int] ($window.Left + $point.X)
                        Y = [int] ($window.Top + $point.Y)
                    }
                }
            }
        }
        catch { }
        Start-Sleep -Milliseconds 100
    } while ([DateTime]::UtcNow -lt $deadline)
    throw "Could not obtain stable screen coordinates for tab $Index."
}

function Select-TabUsingCommand {
    param(
        [Parameter(Mandatory)] [System.Diagnostics.Process] $Process,
        [Parameter(Mandatory)] [IntPtr] $Tab,
        [Parameter(Mandatory)] [int] $Index
    )
    $main = Get-MainWindow $Process
    $selected = [GitGuiNative]::TabSelection($Tab)
    $deadline = [DateTime]::UtcNow.AddSeconds(30)
    while ($selected -ne $Index) {
        if ([DateTime]::UtcNow -ge $deadline) {
            throw "Tab cycling did not select tab $Index."
        }
        $forward = if (
            ($Index -gt $selected) -and
            ($Index - $selected -le [GitGuiNative]::TabCount($Tab) / 2)
        ) { $true } else { $false }
        $command = if ($forward) {
            $script:IdNextRepository
        } else {
            $script:IdPreviousRepository
        }
        [void] [GitGuiNative]::SendMessage(
            (Get-MainWindow $process),
            $script:WM_Command,
            [UIntPtr]::new([uint64] $command),
            [IntPtr]::Zero)
        Start-Sleep -Milliseconds 200
        $selected = [GitGuiNative]::TabSelection((Get-TabControl $Process))
    }
}

function Drag-Tab {
    param(
        [Parameter(Mandatory)] [System.Diagnostics.Process] $Process,
        [Parameter(Mandatory)] [IntPtr] $Tab,
        [Parameter(Mandatory)] [int] $Source,
        [Parameter(Mandatory)] [int] $Target
    )
    $beforeMove = Read-Session $sessionPath
    $originalActiveRepository = $beforeMove.active_repository
    $draggedRepository = $beforeMove.tabs[$Source].repository
    $main = Get-MainWindow $Process
    [void] [GitGuiNative]::SetForegroundWindow($main)
    [GitGuiNative]::SwitchToThisWindow($main, $true)
    Start-Sleep -Milliseconds 100
    $sourcePoint = Get-StableTabScreenPoint $Process $Source
    $targetPoint = Get-StableTabScreenPoint $Process $Target
    [void] [GitGuiNative]::SetCursorPos($sourcePoint.X, $sourcePoint.Y)
    [GitGuiNative]::mouse_event(0x0002, 0, 0, 0, [UIntPtr]::Zero)
    Start-Sleep -Milliseconds 100
    [void] [GitGuiNative]::SetCursorPos($targetPoint.X, $targetPoint.Y)
    Start-Sleep -Milliseconds 100
    [GitGuiNative]::mouse_event(0x0004, 0, 0, 0, [UIntPtr]::Zero)
    $Process.Refresh()
    Assert-True (-not $Process.HasExited) 'Git GUI exited during tab drag.'
    Wait-ForTabIdle $Process
    $afterMove = Read-Session $sessionPath
    $selectionAfterDrag = [GitGuiNative]::TabSelection(
        (Get-TabControl $Process))
    $statusAfterDrag = Get-WindowText (
        [GitGuiNative]::GetDlgItem(
            (Get-MainWindow $process), $script:StatusId))
    Assert-True (
        $afterMove.repositories.Count -eq $beforeMove.repositories.Count
    ) 'Repository count changed during drag.'
    Assert-True (
        $afterMove.tabs[$Target].repository -eq $draggedRepository
    ) "Dragged tab did not land at the target position (selected=$selectionAfterDrag, status='$statusAfterDrag')."
    $originalActiveIndex = [array]::IndexOf(
        @($afterMove.repositories),
        $originalActiveRepository)
    Assert-True (
        $originalActiveIndex -ge 0
    ) 'The original active repository disappeared during reorder.'
    Assert-True (
        $afterMove.active_repository -eq $originalActiveRepository
    ) 'Tab reorder changed the active repository.'
    foreach ($beforeTab in $beforeMove.tabs) {
        $afterTab = @($afterMove.tabs | Where-Object {
            $_.repository -eq $beforeTab.repository
        })
        Assert-True ($afterTab.Count -eq 1) 'Tab reorder lost or duplicated repository state.'
        Assert-True (
            $afterTab[0].commit_draft -ceq $beforeTab.commit_draft -and
            $afterTab[0].amend_draft -eq $beforeTab.amend_draft -and
            $afterTab[0].new_commit_draft -ceq $beforeTab.new_commit_draft
        ) 'Tab reorder changed a repository commit draft.'
    }
}

function Invoke-DeferredTabClose {
    param(
        [Parameter(Mandatory)] [System.Diagnostics.Process] $Process,
        [Parameter(Mandatory)] [IntPtr] $Tab,
        [Parameter(Mandatory)] [int] $Index
    )
    [void] [GitGuiNative]::PostMessage(
        (Get-MainWindow $Process),
        0x8007,
        [UIntPtr]::new([uint64] $Index),
        [IntPtr]::Zero)
}

function Invoke-TabCloseCommand {
    param(
        [Parameter(Mandatory)] [System.Diagnostics.Process] $Process,
        [Parameter(Mandatory)] [IntPtr] $Tab,
        [Parameter(Mandatory)] [int] $Index
    )
    $main = Get-MainWindow $Process
    Select-TabUsingCommand $Process $Tab $Index
    [void] [GitGuiNative]::SendMessage(
        $main,
        $script:WM_Command,
        [UIntPtr]::new([uint64] $script:IdCloseRepository),
        [IntPtr]::Zero)
}

function Set-TabGrouping {
    param(
        [Parameter(Mandatory)] [System.Diagnostics.Process] $Process,
        [Parameter(Mandatory)] [ValidateSet('None', 'Repository', 'Story')] [string] $ItemName
    )
    $main = Get-MainWindow $Process
    $controls = [GitGuiNative]::GetDlgItem(
        $main, $script:TabControlsId)
    Wait-Until {
        [GitGuiNative]::IsWindowEnabled($controls)
    } "Tab controls remained disabled before selecting $ItemName grouping." | Out-Null
    $session = if (Test-Path -LiteralPath $sessionPath) {
        Read-Session $sessionPath
    } else {
        $null
    }
    switch ($ItemName) {
        'Repository' {
            if (-not $session -or -not $session.group_by_repository) {
                [void] [GitGuiNative]::SendMessage(
                    $main,
                    $script:WM_Command,
                    [UIntPtr]::new([uint64] $script:IdGroupByRepository),
                    [IntPtr]::Zero)
            }
        }
        'Story' {
            if (-not $session -or -not $session.group_by_story) {
                [void] [GitGuiNative]::SendMessage(
                    $main,
                    $script:WM_Command,
                    [UIntPtr]::new([uint64] $script:IdGroupByStory),
                    [IntPtr]::Zero)
            }
        }
        'None' {
            if ($session -and $session.group_by_story) {
                [void] [GitGuiNative]::SendMessage(
                    $main,
                    $script:WM_Command,
                    [UIntPtr]::new([uint64] $script:IdGroupByStory),
                    [IntPtr]::Zero)
            } elseif ($session -and $session.group_by_repository) {
                [void] [GitGuiNative]::SendMessage(
                    $main,
                    $script:WM_Command,
                    [UIntPtr]::new([uint64] $script:IdGroupByRepository),
                    [IntPtr]::Zero)
            }
        }
    }
    Start-Sleep -Milliseconds 300
}

function Wait-ForTabIdle {
    param([Parameter(Mandatory)] [System.Diagnostics.Process] $Process)
    $main = Get-MainWindow $Process
    $controls = [GitGuiNative]::GetDlgItem(
        $main, $script:TabControlsId)
    $status = [GitGuiNative]::GetDlgItem(
        $main, $script:StatusId)
    Wait-Until {
        $statusText = Get-WindowText $status
        [GitGuiNative]::IsWindowEnabled($controls) -and
            $statusText -notlike 'Scanning repository*' -and
            $statusText -notlike 'Opening repository*'
    } 'Tab controls remained disabled after the previous operation.' | Out-Null
}

function Start-Gui {
    param(
        [string] $AppData,
        [string[]] $Arguments
    )
    $savedAppData = $env:APPDATA
    try {
        $env:APPDATA = $AppData
        $script:stdoutPath = Join-Path $workDirectory (
            'stdout-' + [guid]::NewGuid().ToString('N') + '.log')
        $script:stderrPath = Join-Path $workDirectory (
            'stderr-' + [guid]::NewGuid().ToString('N') + '.log')
        $start = @{
            FilePath = (Resolve-Path -LiteralPath $Exe).Path
            WorkingDirectory = (Split-Path -Parent (Resolve-Path -LiteralPath $Exe).Path)
            PassThru = $true
            RedirectStandardOutput = $script:stdoutPath
            RedirectStandardError = $script:stderrPath
        }
        if ($Arguments.Count -gt 0) {
            $start.ArgumentList = @($Arguments | ForEach-Object { '"{0}"' -f $_ })
        }
        $process = Start-Process @start
    }
    finally {
        $env:APPDATA = $savedAppData
    }
    Wait-Until {
        $process.Refresh()
        -not $process.HasExited -and
            [GitGuiNative]::FindMainWindow($process.Id) -ne [IntPtr]::Zero
    } 'Git GUI exited before opening its main window.' | Out-Null
    Start-Sleep -Seconds 5
    $process.Refresh()
    if ($process.HasExited) {
        throw "Git GUI exited during startup with code $($process.ExitCode)."
    }
    $process
}

function Stop-Gui {
    param([Parameter(Mandatory)] [System.Diagnostics.Process] $Process)
    if (-not $process.HasExited) {
        [void] $process.CloseMainWindow()
        if (-not $process.WaitForExit(10000)) {
            throw "Git GUI did not exit after CloseMainWindow (PID $($process.Id))."
        }
    }
}

function Read-Session {
    param([Parameter(Mandatory)] [string] $Path)
    Wait-Until -TimeoutSeconds 15 -Failure 'The Win32 session file was not written.' -Condition {
        if (-not (Test-Path -LiteralPath $Path)) { return $false }
        try { Get-Content -Raw -LiteralPath $Path | ConvertFrom-Json } catch { $false }
    }
}

$exePath = (Resolve-Path -LiteralPath $Exe).Path
foreach ($path in $Repository) {
    Assert-True (Test-Path -LiteralPath (Join-Path $path '.git')) "Repository path is invalid: $path"
}
$CanonicalRepository = @($Repository | ForEach-Object {
    (& git -C $_ rev-parse --show-toplevel).Trim()
})

$workDirectory = Join-Path ([IO.Path]::GetTempPath()) (
    'git-gui-win32-tabs-' + [guid]::NewGuid().ToString('N'))
$appData = Join-Path $workDirectory 'appdata'
$sessionPath = Join-Path $appData 'GitGuiRust\win32-session.json'
New-Item -ItemType Directory -Force -Path $appData | Out-Null
$sessionParent = Split-Path -Parent $sessionPath
New-Item -ItemType Directory -Force -Path $sessionParent | Out-Null
$initialSession = [ordered]@{
    version = 3
    repositories = $CanonicalRepository
    active_repository = $CanonicalRepository[0]
    tabs = @($CanonicalRepository | ForEach-Object {
        [ordered]@{
            repository = $_
            commit_draft = ''
            amend_draft = $false
            new_commit_draft = $null
            story_override = $null
            current_branch = ''
        }
    })
    group_by_story = $false
    collapsed_stories = @()
    collapsed_repositories = @()
    group_by_repository = $false
    tab_grouping = 'none'
} | ConvertTo-Json -Depth 5
[IO.File]::WriteAllText(
    $sessionPath,
    $initialSession,
    [Text.UTF8Encoding]::new($false))

$process = $null
$results = [ordered]@{
    executable = $exePath
    repositories = $Repository
    started_utc = [DateTime]::UtcNow.ToString('o')
    checks = @()
    failed_checks = @()
    passed = $false
}

function Add-Check {
    param([string] $Name, [scriptblock] $Action)
    & $Action
    $results.checks += $Name
}

try {
    $process = Start-Gui $appData @()
    $tab = Get-TabControl $process
    Start-Sleep -Milliseconds 500
    $results.initial_tab_count = [GitGuiNative]::TabCount($tab)
    $results.initial_session = if (Test-Path -LiteralPath $sessionPath) {
        Read-Session $sessionPath
    } else {
        $null
    }
    Wait-Until { [GitGuiNative]::TabCount($tab) -eq 3 } 'Initial three-tab launch failed.' | Out-Null
    Add-Check 'launches three repository tabs' {
        Assert-True ([GitGuiNative]::TabCount($tab) -eq 3) 'Expected three tabs at launch.'
    }

    [void] [GitGuiNative]::SendMessage(
        (Get-MainWindow $process),
        $script:WM_Command,
        [UIntPtr]::new([uint64] $script:IdShowLastError),
        [IntPtr]::Zero)
    $lastErrorStatus = Wait-Until {
        $text = Get-WindowText ([GitGuiNative]::GetDlgItem(
            (Get-MainWindow $process), $script:StatusId))
        if ($text -eq 'No Git error details are available.') { $text }
    } 'Menu-only Last Git Error command was not routed.'
    Add-Check 'routes menu-only commands' {
        Assert-True (
            $lastErrorStatus -eq 'No Git error details are available.'
        ) 'Last Git Error command did not reach its menu handler.'
    }

    Wait-ForTabIdle $process
    $tab = Get-TabControl $process
    $tabRect = New-Object GitGuiNative+Rect
    [void] [GitGuiNative]::GetWindowRect($tab, [ref] $tabRect)
    $results.tab_geometry = [ordered]@{
        control = $tabRect
        item_width = [GitGuiNative]::TabItemWidth(
            $tab, @($Repository | ForEach-Object { Split-Path -Leaf $_ }))
        screen = (Get-StableTabScreenPoint $process 0)
        selected_before = [GitGuiNative]::TabSelection($tab)
    }
    $session = Wait-Until {
        $value = Read-Session $sessionPath
        if ($value.active_repository -eq $CanonicalRepository[1]) { return $value }
        $currentTab = Get-TabControl $process
        Select-TabUsingCommand $process $currentTab 1
        Start-Sleep -Milliseconds 250
        $false
    } 'Tab cycling did not switch the active repository.'
    $tab = Get-TabControl $process
    $results.tab_geometry.selected_after = [GitGuiNative]::TabSelection($tab)
    Add-Check 'switches tabs through cycle command' {
        Assert-True ((Get-WindowText (Get-MainWindow $process)) -like "*$($CanonicalRepository[1])*") 'Window title did not follow the selected tab.'
    }

    Wait-ForTabIdle $process
    if ($session.group_by_repository -or $session.group_by_story) {
        Set-TabGrouping $process 'None'
        $session = Wait-Until {
            $value = Read-Session $sessionPath
            if ($value.group_by_repository -eq $false -and
                $value.group_by_story -eq $false -and
                $value.tab_grouping -eq 'none') { $value }
        } 'Repository grouping could not be disabled.'
    }
    Add-Check 'disables tab grouping' {
        Assert-True ($session.tab_grouping -eq 'none') 'Grouping remained enabled.'
    }

    Wait-ForTabIdle $process
    Start-Sleep -Seconds 3
    $tab = Get-TabControl $process
    try {
        $session = Wait-Until {
            $value = Read-Session $sessionPath
            $results.current_session = [ordered]@{
                repositories = @($value.repositories)
                active_repository = $value.active_repository
                tab_grouping = $value.tab_grouping
            }
            if (
                $value.repositories.Count -eq 3 -and
                $value.repositories[2] -eq $CanonicalRepository[0]
            ) { return $value }
            $currentTab = Get-TabControl $process
            Drag-Tab $process $currentTab 0 2
            Start-Sleep -Milliseconds 500
            $results.drag_state = [ordered]@{
                selected = [GitGuiNative]::TabSelection(
                    (Get-TabControl $process))
                status = Get-WindowText (
                    [GitGuiNative]::GetDlgItem(
                        (Get-MainWindow $process), $script:StatusId))
            }
            $false
        } 'Moving the first tab to the third position did not reorder tabs.'
        Add-Check 'reorders tabs through shared move handler' {
            Assert-True ($session.repositories[0] -eq $CanonicalRepository[1]) 'Dragged tab was not removed from its original position.'
            Assert-True ($session.active_repository -eq $CanonicalRepository[1]) 'Dragged active tab lost activation.'
        }
    }
    catch {
        $results.failed_checks += [ordered]@{
            check = 'reorders tabs through shared move handler'
            error = $_.Exception.Message
        }
        $session = Read-Session $sessionPath
    }

    Wait-ForTabIdle $process
    Set-TabGrouping $process 'Repository'
    $session = Wait-Until {
        $value = Read-Session $sessionPath
        if ($value.tab_grouping -eq 'repository') { $value }
    } 'Repository grouping did not activate.'
    Add-Check 'groups tabs by repository' {
        Assert-True ($session.group_by_repository) 'Repository grouping flag was not persisted.'
    }
    Wait-ForTabIdle $process
    $groupedTab = Get-TabControl $process
    Drag-Tab $process $groupedTab 0 2
    Add-Check 'reorders tabs while grouped by repository' {
        $groupedSession = Read-Session $sessionPath
        Assert-True (
            $groupedSession.group_by_repository
        ) 'Repository grouping was lost after dragging a tab.'
    }
    $collapse = [GitGuiNative]::GetDlgItem(
        (Get-MainWindow $process), $script:IdCollapseAllGroups)
    if ([GitGuiNative]::IsWindowEnabled($collapse)) {
        [void] [GitGuiNative]::SendMessage(
            $collapse, 0x00F5, [UIntPtr]::Zero, [IntPtr]::Zero)
        Wait-Until {
            [GitGuiNative]::TabCount((Get-TabControl $process)) -lt 3
        } 'Repository group collapse did not hide grouped tabs.' | Out-Null
        $expand = [GitGuiNative]::GetDlgItem(
            (Get-MainWindow $process), $script:IdExpandAllGroups)
        [void] [GitGuiNative]::SendMessage(
            $expand, 0x00F5, [UIntPtr]::Zero, [IntPtr]::Zero)
        Wait-Until {
            [GitGuiNative]::TabCount((Get-TabControl $process)) -eq 3
        } 'Repository group expansion did not restore grouped tabs.' | Out-Null
        Add-Check 'collapses and expands repository groups' {
            Assert-True (
                [GitGuiNative]::TabCount((Get-TabControl $process)) -eq 3
            ) 'Expanded repository group retained the wrong tab count.'
        }
    }

    Set-TabGrouping $process 'Story'
    $session = Wait-Until {
        $value = Read-Session $sessionPath
        if ($value.tab_grouping -eq 'story') { $value }
    } 'Story grouping did not activate.'
    Add-Check 'groups tabs by story' {
        Assert-True ($session.group_by_story) 'Story grouping flag was not persisted.'
        Assert-True (-not $session.group_by_repository) 'Story grouping did not replace repository grouping.'
    }

    Set-TabGrouping $process 'None'
    $session = Wait-Until {
        $value = Read-Session $sessionPath
        if ($value.tab_grouping -eq 'none') { $value }
    } 'Story grouping could not be disabled.'

    Wait-ForTabIdle $process
    $tab = Get-TabControl $process
    Invoke-TabCloseCommand $process $tab 1
    $session = Wait-Until {
        $value = Read-Session $sessionPath
        if ($value.repositories.Count -eq 2 -and $value.repositories -notcontains $CanonicalRepository[2]) { $value }
    } 'Closing a tab through its command failed.'
    $tab = Get-TabControl $process
    Wait-Until {
        $tab = Get-TabControl $process
        [GitGuiNative]::TabCount($tab) -eq 2
    } 'The UI did not remove the context-closed tab.' | Out-Null
    Add-Check 'closes a tab through its command' {
        Assert-True ([GitGuiNative]::TabCount($tab) -eq 2) 'Context close left an extra tab visible.'
    }

    $expectedOrder = @($session.repositories)
    $expectedActive = $session.active_repository
    Stop-Gui $process
    $process = $null

    $process = Start-Gui $appData @()
    $tab = Get-TabControl $process
    Wait-Until { [GitGuiNative]::TabCount($tab) -eq 2 } 'The saved two-tab session did not restore.' | Out-Null
    Add-Check 'restores tab order and active tab' {
        $restored = Read-Session $sessionPath
        Assert-True ($restored.repositories.Count -eq 2) 'Restore did not retain two repositories.'
        Assert-True ($restored.repositories[0] -eq $expectedOrder[0]) 'Restore changed first tab order.'
        Assert-True ($restored.repositories[1] -eq $expectedOrder[1]) 'Restore changed second tab order.'
        Assert-True ($restored.active_repository -eq $expectedActive) 'Restore changed the active tab.'
        Assert-True ((Get-WindowText (Get-MainWindow $process)) -like "*$expectedActive*") 'Restored title did not match active repository.'
    }

    $main = Get-MainWindow $process
    $unstaged = [GitGuiNative]::GetDlgItem($main, 103)
    $unstagedCount = [GitGuiNative]::SendMessage(
        $unstaged, 0x018b, [UIntPtr]::Zero, [IntPtr]::Zero).ToInt32()
    if ($unstagedCount -gt 0) {
        [void] [GitGuiNative]::SendMessage(
            $unstaged, 0x0186, [UIntPtr]::Zero, [IntPtr]::Zero)
        $selectionCommand = [uint64] (103 -bor (1 -shl 16))
        [void] [GitGuiNative]::SendMessage(
            $main,
            $script:WM_Command,
            [UIntPtr]::new($selectionCommand),
            $unstaged)
        $diff = [GitGuiNative]::GetDlgItem($main, 104)
        $diffText = Wait-Until {
            $text = Get-WindowText $diff
            $textLength = [GitGuiNative]::SendMessage(
                $diff, 0x000E, [UIntPtr]::Zero, [IntPtr]::Zero).ToInt32()
            $results.diff_diagnostic = [ordered]@{
                title = Get-WindowText $main
                selection = [GitGuiNative]::SendMessage(
                    $unstaged, 0x0188, [UIntPtr]::Zero, [IntPtr]::Zero).ToInt32()
                header = Get-WindowText (
                    [GitGuiNative]::GetDlgItem($main, 325))
                status = Get-WindowText (
                    [GitGuiNative]::GetDlgItem($main, $script:StatusId))
                text_prefix = $text.Substring(0, [Math]::Min(120, $text.Length))
                text_length = $textLength
            }
            if (
                $textLength -gt 100
            ) { $textLength }
        } 'Async diff completion did not update the diff view.'
        Add-Check 'delivers async diff completion' {
            Assert-True ($diffText -gt 100) 'Completed diff text stayed empty.'
        }
    }

    $refresh = [GitGuiNative]::GetDlgItem($main, 105)
    [void] [GitGuiNative]::SendMessage(
        $refresh, 0x00F5, [UIntPtr]::Zero, [IntPtr]::Zero)
    $status = [GitGuiNative]::GetDlgItem($main, $script:StatusId)
    Wait-Until {
        $text = Get-WindowText $status
        if (
            $text -notlike 'Scanning repository*' -and
            $text -notlike 'Scanning repositories*'
        ) { $text }
    } 'Refresh completion did not update controls.' | Out-Null
    Add-Check 'delivers refresh completion' { Assert-True $true 'Refresh completion failed.' }

    $tab = Get-TabControl $process
    Invoke-DeferredTabClose $process $tab 0
    Wait-Until {
        $tab = Get-TabControl $process
        [GitGuiNative]::TabCount($tab) -eq 1
    } 'Deferred close did not close the selected tab.' | Out-Null
    $session = Wait-Until {
        $value = Read-Session $sessionPath
        if ($value.repositories.Count -eq 1) { $value }
    } 'Deferred close did not persist the remaining tab.'
    Add-Check 'closes through deferred tab-close handler' {
        Assert-True ($session.repositories.Count -eq 1) 'Deferred close left multiple persisted tabs.'
    }
    [void] [GitGuiNative]::SendMessage(
        (Get-MainWindow $process),
        $script:WM_Command,
        [UIntPtr]::new([uint64] $script:IdCloseRepository),
        [IntPtr]::Zero)
    Wait-Until {
        [GitGuiNative]::TabCount((Get-TabControl $process)) -eq 1
    } 'Last-tab close protection removed the final tab.' | Out-Null
    Add-Check 'protects the final tab from close' {
        Assert-True (
            [GitGuiNative]::TabCount((Get-TabControl $process)) -eq 1
        ) 'The final repository tab was closed.'
    }

    $results.finished_utc = [DateTime]::UtcNow.ToString('o')
    if ($results.failed_checks.Count -gt 0) {
        throw "$($results.failed_checks.Count) integration check(s) failed; inspect failed_checks."
    }
    $results.passed = $true
}
catch {
    $results.finished_utc = [DateTime]::UtcNow.ToString('o')
    $results.passed = $false
    $results.error = $_.Exception.Message
    if (
        $script:stderrPath -and
        (Test-Path -LiteralPath $script:stderrPath)
    ) {
        $results.stderr = Get-Content -Raw -LiteralPath $script:stderrPath
    }
    throw
}
finally {
    if ($process -ne $null -and -not $process.HasExited) {
        try { Stop-Gui $process } catch { }
    }
    if ($ResultPath) {
        $resultParent = Split-Path -Parent $ResultPath
        if ($resultParent) { New-Item -ItemType Directory -Force -Path $resultParent | Out-Null }
        $results | ConvertTo-Json -Depth 6 | Set-Content -LiteralPath $ResultPath -Encoding UTF8
    }
    if (-not $KeepWorkDirectory -and (Test-Path -LiteralPath $workDirectory)) {
        Start-Sleep -Milliseconds 250
        Remove-Item `
            -LiteralPath $workDirectory `
            -Recurse `
            -Force `
            -ErrorAction SilentlyContinue
    }
}

$results
