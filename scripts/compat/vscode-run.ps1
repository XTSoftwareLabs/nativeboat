# Runs a native VS Code build with its own user data and extensions folders,
# a folder and its README open, and settings that skip the start page and
# the AI sign-in, then saves a window snapshot, its output and VS Code's
# logs into -OutputDirectory. A task the folder runs when it opens shows the
# integrated terminal. -Environment sets variables such as
# NATIVEBOAT_TRACE_IPC=1, VSCODE_ARGUMENTS=--log=trace (more command line
# arguments) or VSCODE_OPEN=src/app.ts (the file to open instead of the
# README) for the run, and -Settings is a JSON object of
# more settings, such as {"workbench.editorAssociations": {...}}. -Steps
# drives the window after the wait (see app-snapshot.ps1), such as
# chord:ctrl+shift+F, type:needle, wait:5, shot:search. -Executable runs
# another build, such as Electron's, with -AppArguments first.
param(
    [Parameter(Mandatory)][string]$Out,
    [Parameter(Mandatory)][string]$OutputDirectory,
    [Parameter(Mandatory)][string]$Folder,
    [int]$WaitSeconds = 120,
    [string[]]$Environment = @(),
    [string]$Settings = '',
    [string[]]$Steps = @(),
    [string]$Executable = '',
    [string[]]$AppArguments = @()
)
$ErrorActionPreference = 'Stop'
foreach ($setting in $Environment | Where-Object { $_ }) {
    $name, $value = $setting -split '=', 2
    Set-Item "env:$($name.Trim())" $value
}
# The application, not the executable that runs its child processes.
# (A name of its own: PowerShell's names ignore case, and $Executable is a string.)
$program = if ($Executable) { Get-Item $Executable } else {
    Get-ChildItem $Out -Filter *.exe | Where-Object { $_.Name -notlike '*-node.exe' } | Select-Object -First 1
}
if (-not $program) { throw "No executable in $Out" }
$user = Join-Path $OutputDirectory 'data\User'
New-Item -ItemType Directory -Force $user | Out-Null
# Ordered, so every run writes the same file: a hashtable's order follows
# string hashes, which differ from process to process.
$values = [ordered]@{
    'workbench.startupEditor' = 'none'
    'chat.disableAIFeatures' = $true
    'telemetry.telemetryLevel' = 'off'
    'update.mode' = 'none'
    'extensions.autoUpdate' = $false
    'workbench.enableExperiments' = $false
    'task.allowAutomaticTasks' = 'on'
}
if ($Settings) {
    foreach ($property in ($Settings | ConvertFrom-Json).PSObject.Properties) { $values[$property.Name] = $property.Value }
}
$values | ConvertTo-Json -Depth 8 | Set-Content (Join-Path $user 'settings.json')
$tasks = Join-Path $Folder '.vscode'
New-Item -ItemType Directory -Force $tasks | Out-Null
[ordered]@{
    version = '2.0.0'
    tasks = @([ordered]@{
        label = 'native terminal'
        type = 'shell'
        command = 'echo native terminal works; Get-Location'
        runOptions = [ordered]@{ runOn = 'folderOpen' }
        presentation = [ordered]@{ reveal = 'always' }
    })
} | ConvertTo-Json -Depth 8 | Set-Content (Join-Path $tasks 'tasks.json')
$arguments = @($AppArguments) + "--user-data-dir=$OutputDirectory\data", "--extensions-dir=$OutputDirectory\extensions",
    '--enable-smoke-test-driver', '--disable-workspace-trust', $Folder
# The file to open: VSCODE_OPEN, relative to the folder, or its README.
$arguments += Join-Path $Folder ($env:VSCODE_OPEN ? $env:VSCODE_OPEN : 'README.md')
# More command line arguments, such as --log=trace, from VSCODE_ARGUMENTS.
if ($env:VSCODE_ARGUMENTS) { $arguments += $env:VSCODE_ARGUMENTS -split ' ' | Where-Object { $_ } }
& (Join-Path $PSScriptRoot '..\app-snapshot.ps1') -Executable $program.FullName -OutputDirectory $OutputDirectory `
    -WaitSeconds $WaitSeconds -Arguments $arguments -Steps $Steps
$childPath = $program.FullName -replace '\.exe$', '-node.exe'
Get-Process | Where-Object { $_.Path -eq $program.FullName -or $_.Path -eq $childPath } |
    Stop-Process -Force -ErrorAction SilentlyContinue
$logs = Join-Path $OutputDirectory 'data\logs'
if (Test-Path $logs) { Copy-Item $logs (Join-Path $OutputDirectory 'logs') -Recurse }
Remove-Item (Join-Path $OutputDirectory 'data'), (Join-Path $OutputDirectory 'extensions'), (Join-Path $OutputDirectory 'profile') `
    -Recurse -Force -ErrorAction SilentlyContinue
Get-ChildItem (Join-Path $OutputDirectory 'logs') -Recurse -Filter *.log -ErrorAction SilentlyContinue |
    Select-String -Pattern 'error|failed' -SimpleMatch:$false | Select-Object -First 60 | ForEach-Object { Write-Host $_ }
