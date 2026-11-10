# Copilot session: fe191e83-fcaf-45a1-aee2-865fe2592e65; title: Story tab grouping
# Windows helper tests use a fake Azure CLI, never the developer's credentials.
$ErrorActionPreference = 'Stop'
$checks = 0
function Assert($Condition, [string] $Message) {
	if (-not $Condition) { throw $Message }
	$script:checks++
}
$helper = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..\lib\story-details.ps1'))
$tokens = $null
$errors = $null
$ast = [Management.Automation.Language.Parser]::ParseFile($helper, [ref] $tokens, [ref] $errors)
Assert ($errors.Count -eq 0) 'Helper parses without syntax errors'
$convert = $ast.Find({ param($node)
	$node -is [Management.Automation.Language.FunctionDefinitionAst] -and
	$node.Name -eq 'ConvertTo-StoryText'
}, $true)
. ([scriptblock]::Create($convert.Extent.Text))
Assert ((ConvertTo-StoryText '<p>A &amp; B</p><div>&lt;literal&gt;<br>next</div>') -eq "A & B`n<literal>`nnext") 'HTML blocks and entities become plain text'
Assert ((ConvertTo-StoryText '<script>bad()</script><style>x{}</style><p>safe</p>') -eq 'safe') 'Script and style bodies removed'
Assert ((ConvertTo-StoryText '') -eq '') 'Empty description supported'

$root = Join-Path ([IO.Path]::GetTempPath()) ('git-gui-story-' + [guid]::NewGuid())
$null = New-Item -ItemType Directory -Path $root
$originalPath = $env:PATH
$exitCode = 0
try {
	$utf8 = New-Object Text.UTF8Encoding($false)
	[IO.File]::WriteAllText((Join-Path $root 'az.cmd'), "@echo off`r`nif `"%1`"==`"devops`" (type `"%~dp0defaults.txt`") else (type `"%~dp0item.json`")`r`n", $utf8)
	[IO.File]::WriteAllText((Join-Path $root 'defaults.txt'), "[defaults]`r`norganization = https://dev.azure.com/example`r`nproject = Irrelevant`r`n", $utf8)
	$fixture = @{id = 42; fields = @{
		'System.Title' = 'Example title'
		'System.Description' = '<p>Example &amp; description</p>'
		'Microsoft.VSTS.Common.AcceptanceCriteria' = '<div>Expected outcome</div>'
	}} | ConvertTo-Json -Depth 4
	[IO.File]::WriteAllText((Join-Path $root 'item.json'), $fixture, $utf8)
	$env:PATH = "$root;$originalPath"
	$lines = @(& powershell.exe -NoLogo -NoProfile -NonInteractive -File $helper -Story 42)
	Assert ($LASTEXITCODE -eq 0 -and $lines.Count -eq 4 -and $lines[0] -eq 'ok') 'Helper succeeds with CLI defaults and no Git remote'
	$title = [Text.Encoding]::UTF8.GetString([Convert]::FromBase64String($lines[1]))
	$description = [Text.Encoding]::UTF8.GetString([Convert]::FromBase64String($lines[2]))
	$url = [Text.Encoding]::UTF8.GetString([Convert]::FromBase64String($lines[3]))
	Assert ($title -eq 'Example title') 'Title encoded correctly'
	Assert ($description -eq "Example & description`n`nAcceptance criteria`nExpected outcome") 'Description and criteria retained'
	Assert ($url -eq 'https://dev.azure.com/example/_workitems/edit/42') 'Organization-scoped card URL'
	$wish = (Get-Command wish.exe -CommandType Application -ErrorAction Stop).Source
	$guiTest = Join-Path $PSScriptRoot 'story-details.tcl'
	$stdout = Join-Path $root 'wish.out'
	$stderr = Join-Path $root 'wish.err'
	$desktop = Start-Process -FilePath $wish -ArgumentList "`"$guiTest`" --live 42" `
		-RedirectStandardOutput $stdout -RedirectStandardError $stderr -PassThru
	$desktopHandle = $desktop.Handle
	if (-not $desktop.WaitForExit(30000)) {
		Stop-Process -Id $desktop.Id
		throw 'Desktop Wish story regression timed out.'
	}
	$desktop.WaitForExit()
	$desktop.Refresh()
	Assert ($desktop.ExitCode -eq 0) ("Desktop Wish lookup failed: " +
		[IO.File]::ReadAllText($stdout) + [IO.File]::ReadAllText($stderr))
	Assert ([IO.File]::ReadAllText($stdout).Contains('PASS: 8 live ADO story checks')) 'Desktop Wish displays fetched title and description without a console'
	$lines = @(& powershell.exe -NoLogo -NoProfile -NonInteractive -File $helper -Story 42 -Organization https://dev.azure.com/override)
	Assert ($LASTEXITCODE -eq 0 -and [Text.Encoding]::UTF8.GetString([Convert]::FromBase64String($lines[3])) -eq 'https://dev.azure.com/override/_workitems/edit/42') 'Explicit organization overrides CLI default'
	$lines = @(& powershell.exe -NoLogo -NoProfile -NonInteractive -File $helper -Story 42 -Organization 'https://example.invalid;echo')
	Assert ($LASTEXITCODE -eq 1 -and $lines[0] -eq 'error') 'Invalid or injectable organization rejected'
	[IO.File]::WriteAllText((Join-Path $root 'defaults.txt'), "[defaults]`r`nproject = OnlyProject`r`n", $utf8)
	$lines = @(& powershell.exe -NoLogo -NoProfile -NonInteractive -File $helper -Story 42)
	Assert ($LASTEXITCODE -eq 1 -and $lines[0] -eq 'error') 'Missing organization explicitly reported'
	[IO.File]::WriteAllText((Join-Path $root 'item.json'), '{"id":43,"fields":{"System.Title":"Wrong item"}}', $utf8)
	$lines = @(& powershell.exe -NoLogo -NoProfile -NonInteractive -File $helper -Story 42 -Organization https://dev.azure.com/example)
	Assert ($LASTEXITCODE -eq 1 -and $lines[0] -eq 'error') 'Wrong story ID rejected'
	[IO.File]::WriteAllText((Join-Path $root 'az.cmd'), "@echo off`r`necho Authentication required 1>&2`r`nexit /b 1`r`n", $utf8)
	$lines = @(& powershell.exe -NoLogo -NoProfile -NonInteractive -File $helper -Story 42 -Organization https://dev.azure.com/example)
	Assert ($LASTEXITCODE -eq 1 -and $lines[0] -eq 'error') 'CLI error is not returned as success'
	Assert ([Text.Encoding]::UTF8.GetString([Convert]::FromBase64String($lines[1])).Contains('Authentication required')) 'CLI error explanation preserved'
	Write-Output "PASS: $checks PowerShell story helper checks"
} catch {
	[Console]::Error.WriteLine($_)
	$exitCode = 1
} finally {
	$env:PATH = $originalPath
	Remove-Item -LiteralPath $root -Recurse -Force
}
exit $exitCode
