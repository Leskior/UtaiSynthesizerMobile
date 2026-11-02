param([string]$Python = 'D:\miniconda3\python.exe')
$ErrorActionPreference = 'Stop'
& $Python (Join-Path $PSScriptRoot 'desktop-control.py') start
if ($LASTEXITCODE -ne 0) { throw 'Desktop control did not start. Check the UAC dialog or startup log.' }
