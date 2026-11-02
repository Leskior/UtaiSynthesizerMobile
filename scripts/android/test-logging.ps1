param([string]$Workspace = 'D:\Desktop\temp_dir')
$ErrorActionPreference = 'Stop'
$repoRoot = (Resolve-Path (Join-Path $PSScriptRoot '../..')).Path
. (Join-Path $Workspace '_tools/env_android.ps1')
$testRoot = Join-Path $Workspace '_rt/logging-tests'
New-Item -ItemType Directory -Force -Path $testRoot | Out-Null
$manifest = @'
[package]
name = "utai-logging-check"
version = "0.1.0"
edition = "2021"
[dependencies]
parking_lot = "0.12"
serde = { version = "1", features = ["derive"] }
tracing = "0.1"
tracing-subscriber = "0.3"
time = { version = "0.3", features = ["formatting", "macros"] }
[lib]
path = "lib.rs"
'@
[IO.File]::WriteAllText((Join-Path $testRoot 'Cargo.toml'), $manifest, [Text.UTF8Encoding]::new($false))
$module = (Join-Path $repoRoot 'src-tauri/src/logging.rs').Replace('\', '/')
# Only Windows process liveness is unrelated to these logging-module tests.
$source = 'mod crashlog { pub fn pid_alive(_: u32) -> bool { false } }' + "`n"
$source += '#[path = "' + $module + '"]' + "`nmod logging;`n"
[IO.File]::WriteAllText((Join-Path $testRoot 'lib.rs'), $source, [Text.UTF8Encoding]::new($false))
& cargo test --offline --manifest-path (Join-Path $testRoot 'Cargo.toml') --target x86_64-pc-windows-gnu --target-dir (Join-Path $testRoot 'target')
if ($LASTEXITCODE -ne 0) { throw 'Logging module tests failed' }
