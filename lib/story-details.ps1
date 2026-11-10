# Copilot session: fe191e83-fcaf-45a1-aee2-865fe2592e65; title: Story tab grouping
param(
	[Parameter(Mandatory = $true)]
	[ValidatePattern('^[1-9][0-9]*$')]
	[string] $Story,
	[string] $Organization = ''
)

$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
[Console]::OutputEncoding = New-Object System.Text.UTF8Encoding($false)

function Invoke-AzRead([string[]] $Arguments) {
	$az = Get-Command az -CommandType Application -ErrorAction Stop | Select-Object -First 1
	$start = New-Object System.Diagnostics.ProcessStartInfo
	if ($env:OS -eq 'Windows_NT') {
		$start.FileName = $env:ComSpec
		$start.Arguments = '/d /s /c ""' + $az.Source + '" ' + ($Arguments -join ' ') + '"'
	} else {
		$start.FileName = $az.Source
		$start.Arguments = $Arguments -join ' '
	}
	$start.UseShellExecute = $false
	$start.CreateNoWindow = $true
	$start.RedirectStandardOutput = $true
	$start.RedirectStandardError = $true
	$start.StandardOutputEncoding = [System.Text.Encoding]::UTF8
	$start.StandardErrorEncoding = [System.Text.Encoding]::UTF8
	$start.EnvironmentVariables['AZURE_CORE_NO_COLOR'] = 'true'
	$start.EnvironmentVariables['PYTHONIOENCODING'] = 'utf-8'
	$process = New-Object System.Diagnostics.Process
	$process.StartInfo = $start
	try {
		$null = $process.Start()
		$stdout = $process.StandardOutput.ReadToEndAsync()
		$stderr = $process.StandardError.ReadToEndAsync()
		if (-not $process.WaitForExit(45000)) {
			if ($env:OS -eq 'Windows_NT') {
				& "$env:SystemRoot\System32\taskkill.exe" /PID $process.Id /T /F > $null 2>&1
				if ($LASTEXITCODE -ne 0 -and -not $process.HasExited) {
					throw 'Azure CLI timed out and could not be stopped.'
				}
			} else {
				$process.Kill()
			}
			throw 'Azure CLI timed out. Use Refresh to retry.'
		}
		$output = $stdout.GetAwaiter().GetResult()
		$errorText = $stderr.GetAwaiter().GetResult()
		if ($process.ExitCode -ne 0) {
			throw "Azure CLI lookup failed. Check your ADO organization and sign-in, then use Refresh.`n$errorText"
		}
		return $output
	} finally {
		$process.Dispose()
	}
}

function ConvertTo-StoryText([string] $Html) {
	$text = [regex]::Replace($Html, '(?is)<(script|style)\b[^>]*>.*?</\1\s*>', '')
	$text = [regex]::Replace($text, '(?i)<br\s*/?>|</(?:p|div|li|h[1-6]|tr)\s*>', "`n")
	$text = [regex]::Replace($text, '<[^>]*>', '')
	$text = [System.Net.WebUtility]::HtmlDecode($text).Replace([char]0xa0, ' ')
	$text = [regex]::Replace($text, '[ \t]+', ' ')
	$text = [regex]::Replace($text, ' *\r?\n *', "`n")
	return [regex]::Replace($text, '\n{3,}', "`n`n").Trim()
}

function Write-Encoded([string] $Text) {
	[Console]::WriteLine([Convert]::ToBase64String([System.Text.Encoding]::UTF8.GetBytes($Text)))
}

try {
	if (-not $Organization) {
		$defaults = Invoke-AzRead -Arguments @('devops', 'configure', '--list')
		$inDefaults = $false
		foreach ($line in ($defaults -split '\r?\n')) {
			if ($line -match '^\[(.+)\]$') { $inDefaults = $Matches[1] -eq 'defaults' }
			if ($inDefaults -and $line -match '^\s*organization\s*=\s*(.+?)\s*$') {
				$Organization = $Matches[1]
				break
			}
		}
	}
	$Organization = $Organization.TrimEnd('/')
	if ($Organization -notmatch '^https://(?:dev\.azure\.com/[A-Za-z0-9_-]+|[A-Za-z0-9-]+\.visualstudio\.com)$') {
		throw 'Configure an ADO organization with az devops configure --defaults organization=https://dev.azure.com/ORG.'
	}
	$item = Invoke-AzRead -Arguments @('boards', 'work-item', 'show', '--id', $Story,
		'--organization', $Organization, '--detect', 'false', '--output', 'json',
		'--only-show-errors') | ConvertFrom-Json
	if ([string] $item.id -ne $Story -or [string]::IsNullOrWhiteSpace($item.fields.'System.Title')) {
		throw 'Azure CLI returned an invalid work item.'
	}
	$description = ConvertTo-StoryText $item.fields.'System.Description'
	$criteria = ConvertTo-StoryText $item.fields.'Microsoft.VSTS.Common.AcceptanceCriteria'
	if ($criteria) {
		if ($description) { $description += "`n`n" }
		$description += "Acceptance criteria`n$criteria"
	}
	[Console]::WriteLine('ok')
	Write-Encoded $item.fields.'System.Title'
	Write-Encoded $description
	Write-Encoded "$Organization/_workitems/edit/$Story"
} catch {
	[Console]::WriteLine('error')
	Write-Encoded $_.Exception.Message
	exit 1
}
