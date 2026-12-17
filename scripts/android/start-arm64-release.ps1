param([string]$TrainingDataset = 'Leskior/utai-mobile-runtimes')
$ErrorActionPreference = 'Stop'
if ($TrainingDataset -notmatch '^[A-Za-z0-9_-]+/[A-Za-z0-9_.-]+$') { throw 'Expected a Hugging Face owner/dataset ID' }
$repo = (Resolve-Path (Join-Path $PSScriptRoot '../..')).Path
$existing = Get-CimInstance Win32_Process | Where-Object {
    $_.Name -eq 'cargo.exe' -or ($_.Name -in @('powershell.exe','cmd.exe') -and $_.ProcessId -ne $PID -and $_.CommandLine -match '(-File\s+\S*build-arm64\.ps1|run-arm64-release\.cmd)')
}
if ($existing) { throw "Build already active (PID $($existing.ProcessId -join ', '))" }
$buildId = Get-Date -Format 'yyyyMMdd-HHmmss'
$worker = Join-Path $PSScriptRoot 'run-arm64-release.cmd'
$command = 'C:\Windows\System32\cmd.exe /d /c ""{0}" {1} {2}"' -f $worker, $TrainingDataset, $buildId
$result = Invoke-CimMethod -ClassName Win32_Process -MethodName Create -Arguments @{ CommandLine = $command; CurrentDirectory = $repo }
if ($result.ReturnValue -ne 0) { throw "Win32_Process.Create failed: $($result.ReturnValue)" }
"Build PID $($result.ProcessId); log $repo\releases\arm64-release-$buildId.log"
