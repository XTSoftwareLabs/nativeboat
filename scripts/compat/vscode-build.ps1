# Builds VS Code natively for the VS Code workflow. Stops after -Minutes so
# that a later job can resume from the generated-crate cache, and writes
# `state=built|partial|failed` to $env:GITHUB_OUTPUT when it is set.
param(
    [Parameter(Mandatory)][string]$Nativeboat,
    [Parameter(Mandatory)][string]$Repository,
    [Parameter(Mandatory)][string]$Work,
    [Parameter(Mandatory)][string]$Out,
    [Parameter(Mandatory)][string]$Log,
    [int]$Minutes = 290,
    # JSON settings merged into vscode.json, lists appended, for one run.
    [string]$Extra = ''
)
$ErrorActionPreference = 'Stop'
$env:NATIVEBOAT_KEEP_GOING = '1'
# The linker map names the frames of stack samples (scripts/sample-stacks.py).
$env:NATIVEBOAT_LINK_MAP = Join-Path (Split-Path $Out) 'native.map'
# The module map names the compiled modules (`mN`) in those frames; each
# build appends to it, so it starts empty.
$env:NATIVEBOAT_MODULE_MAP = Join-Path (Split-Path $Out) 'modules.txt'
Remove-Item $env:NATIVEBOAT_MODULE_MAP -ErrorAction SilentlyContinue
$config = Join-Path $PSScriptRoot 'vscode.json'
if ($Extra) {
    $settings = Get-Content $config -Raw | ConvertFrom-Json
    foreach ($property in ($Extra | ConvertFrom-Json).PSObject.Properties) {
        $known = $settings.PSObject.Properties[$property.Name]
        if ($known -and $known.Value -is [array] -and $property.Value -is [array]) {
            $known.Value = @($known.Value) + @($property.Value)
        } elseif ($known) {
            $known.Value = $property.Value
        } else {
            $settings | Add-Member -NotePropertyName $property.Name -NotePropertyValue $property.Value
        }
    }
    $config = Join-Path (Split-Path $Log) 'vscode-config.json'
    $settings | ConvertTo-Json -Depth 8 | Set-Content $config
    Write-Host "config: $(Get-Content $config -Raw)"
}
$arguments = 'build', $Repository, '--config', $config, '--out', $Out, '--work-dir', $Work
$process = Start-Process -FilePath $Nativeboat -ArgumentList $arguments -NoNewWindow -PassThru `
    -RedirectStandardOutput "$Log.out" -RedirectStandardError "$Log.err"
$null = $process.Handle
if ($process.WaitForExit($Minutes * 60 * 1000)) {
    $state = if ($process.ExitCode -eq 0) { 'built' } else { 'failed' }
} else {
    taskkill /F /T /PID $process.Id | Out-Null
    $process.WaitForExit()
    $state = 'partial'
}
Get-Content "$Log.err", "$Log.out" | Set-Content $Log
# A process the build started can outlive taskkill (a tool's detached
# helper, as esbuild's service is) and hold the logs open a while; they
# are only copies, so one still open after a minute is left behind.
foreach ($file in "$Log.err", "$Log.out") {
    foreach ($attempt in 1..30) {
        try {
            Remove-Item $file -ErrorAction Stop
            break
        } catch {
            if ($attempt -eq 30) { Write-Warning "$file stays open: $_" } else { Start-Sleep -Seconds 2 }
        }
    }
}
if ($state -eq 'built') {
    # VS Code's own builds leave its test extensions out; they are not
    # compiled here either (vscode.json), so they would only fail to load.
    foreach ($name in 'vscode-api-tests', 'vscode-colorize-tests', 'vscode-colorize-perf-tests', 'vscode-test-resolver') {
        Remove-Item (Join-Path $Out "resources\app\extensions\$name") -Recurse -Force -ErrorAction SilentlyContinue
    }
}
$lines = Get-Content $Log
$compiled = @($lines | Select-String -SimpleMatch '(compiled)').Count
$hits = @($lines | Select-String -SimpleMatch '(cache hit)').Count
Write-Host "state $state, $compiled crates compiled, $hits from the cache"
$lines | Select-Object -Last 40 | Write-Host
if ($env:GITHUB_OUTPUT) { "state=$state" >> $env:GITHUB_OUTPUT }
