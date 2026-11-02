param([string]$Workspace = 'D:\Desktop\temp_dir')
$ErrorActionPreference = 'Stop'
$repoRoot = (Resolve-Path (Join-Path $PSScriptRoot '../..')).Path
. (Join-Path $Workspace '_tools/env_android.ps1')
# Test the actual native metadata module on the build host without building a desktop app.
$testRoot = Join-Path $Workspace '_rt/native-mdx-tests'
New-Item -ItemType Directory -Force -Path $testRoot | Out-Null
$manifest = @'
[package]
name = "utai-native-mdx-check"
version = "0.1.0"
edition = "2021"
[dependencies]
md5 = "0.8"
serde_json = "1"
[lib]
path = "lib.rs"
'@
[IO.File]::WriteAllText((Join-Path $testRoot 'Cargo.toml'), $manifest, [Text.UTF8Encoding]::new($false))
$module = (Join-Path $repoRoot 'src-tauri/src/separation/native_mdx.rs').Replace('\', '/')
$source = '#[path = "' + $module + '"]' + "`nmod native_mdx;`n"
$policy = (Join-Path $repoRoot 'src-tauri/src/inference/android_policy.rs').Replace('\', '/')
$source += '#[path = "' + $policy + '"]' + "`nmod android_policy;`n"
[IO.File]::WriteAllText((Join-Path $testRoot 'lib.rs'), $source, [Text.UTF8Encoding]::new($false))
& cargo test --manifest-path (Join-Path $testRoot 'Cargo.toml') --target x86_64-pc-windows-gnu --target-dir (Join-Path $testRoot 'target')
if ($LASTEXITCODE -ne 0) { throw 'Native model metadata tests failed' }
