param([string]$Workspace = 'D:\Desktop\temp_dir', [switch]$CleanApk,
    [ValidateSet('Debug', 'Release')][string]$Configuration = 'Debug', [switch]$ReleaseCheck)
$ErrorActionPreference = 'Stop'
$repoRoot = (Resolve-Path (Join-Path $PSScriptRoot '../..')).Path
$ffmpeg = Join-Path $Workspace '_rt/ff/arm64/prefix/bin/libffmpeg.so'
if (-not (Test-Path -LiteralPath $ffmpeg)) {
    throw 'Build the arm64 encoders first with scripts/android/build-ffmpeg-arm64.sh'
}
. (Join-Path $Workspace '_tools/env_android.ps1')
# Direct Gradle builds do not run Tauri CLI's version synchronization.
$tauriConfig = Get-Content (Join-Path $repoRoot 'src-tauri/tauri.conf.json') -Raw | ConvertFrom-Json
$packageVersion = $tauriConfig.version
if ($packageVersion -notmatch '^(\d+\.\d+\.\d+)\+android\.(\d+)$') { throw 'App version must be upstream major.minor.patch+android.revision' }
$version = $Matches[1] + '.' + $Matches[2]
$versionCode = $tauriConfig.bundle.android.versionCode
if ($versionCode -isnot [long] -and $versionCode -isnot [int]) { throw 'Android versionCode must be an explicit integer' }
if ($versionCode -lt 1 -or $versionCode -gt 2100000000) { throw 'Android versionCode is outside the supported range' }
$npmVersion = (Get-Content (Join-Path $repoRoot 'package.json') -Raw | ConvertFrom-Json).version
$cargoText = Get-Content (Join-Path $repoRoot 'src-tauri/Cargo.toml') -Raw
if ($npmVersion -ne $packageVersion -or $cargoText -notmatch ('(?m)^version = "' + [regex]::Escape($packageVersion) + '"\r?$')) { throw 'Package, Cargo and Tauri versions must agree' }
$tauriProperties = Join-Path $repoRoot 'src-tauri/gen/android/app/tauri.properties'
if (-not (Test-Path -LiteralPath $tauriProperties)) { throw 'Initialize the local Tauri Android project before building' }
[IO.File]::WriteAllText($tauriProperties, "# Generated from tauri.conf.json by build-arm64.ps1`ntauri.android.versionName=$version`ntauri.android.versionCode=$versionCode`n", [Text.UTF8Encoding]::new($false))
if ($ReleaseCheck -and $Configuration -ne 'Release') { throw '-ReleaseCheck requires -Configuration Release' }
$cargoProfile = if ($Configuration -eq 'Release') { 'release' } else { 'debug' }
$gradleVariant = "Arm64$Configuration"
$signingNames = @('UTAI_ANDROID_STORE_FILE', 'UTAI_ANDROID_STORE_PASSWORD', 'UTAI_ANDROID_KEY_ALIAS', 'UTAI_ANDROID_KEY_PASSWORD')
$savedSigningEnv = @{}
foreach ($name in $signingNames) { $savedSigningEnv[$name] = [Environment]::GetEnvironmentVariable($name, 'Process') }
# Keep Android builds small; restore temporary environment settings on exit.
$savedProfileEnv = @{}
foreach ($name in @('CARGO_PROFILE_DEV_DEBUG', 'CARGO_PROFILE_DEV_INCREMENTAL', 'CARGO_INCREMENTAL')) {
    $savedProfileEnv[$name] = [Environment]::GetEnvironmentVariable($name, 'Process')
}
$env:CARGO_PROFILE_DEV_DEBUG = '0'
$env:CARGO_PROFILE_DEV_INCREMENTAL = 'false'
$env:CARGO_INCREMENTAL = '0'
Push-Location $repoRoot
try {
    if ($Configuration -eq 'Release') {
        . (Join-Path $PSScriptRoot 'release-signing.ps1')
        Initialize-UtaiReleaseSigning
    }
    & npm.cmd run build
    if ($LASTEXITCODE -ne 0) { throw 'Frontend build failed' }
    Push-Location (Join-Path $repoRoot 'src-tauri')
    try {
        # Modern arm64 phones can use 16 KB pages. NDK 27 otherwise links Rust at 4 KB.
        $cargoArgs = @('rustc', '--locked', '--lib', '--crate-type', 'cdylib', '--target', 'aarch64-linux-android', '--features', 'custom-protocol')
        if ($Configuration -eq 'Release') { $cargoArgs += '--release' }
        # Release already strips symbols via Cargo.toml; keep its cached compiler arguments stable.
        $rustcArgs = @('-C', 'link-arg=-Wl,-z,max-page-size=16384')
        if ($Configuration -eq 'Debug') { $rustcArgs = @('-C', 'strip=symbols') + $rustcArgs }
        & cargo @cargoArgs -- @rustcArgs
        if ($LASTEXITCODE -ne 0) { throw 'arm64 Rust build failed' }
    } finally { Pop-Location }
    $jniDir = Join-Path $repoRoot 'src-tauri/gen/android/app/src/main/jniLibs/arm64-v8a'
    Copy-Item -LiteralPath (Join-Path $Workspace "_rt/target/aarch64-linux-android/$cargoProfile/libutai_lib.so") -Destination $jniDir -Force
    Copy-Item -LiteralPath $ffmpeg -Destination $jniDir -Force
    # Generated Android projects otherwise keep Tauri's template launcher icon.
    # The tracked density/adaptive resources are generated from the root icon.png.
    $androidRes = Join-Path $repoRoot 'src-tauri/gen/android/app/src/main/res'
    Get-ChildItem -LiteralPath (Join-Path $repoRoot 'src-tauri/icons/android') -Directory | ForEach-Object {
        Copy-Item -LiteralPath $_.FullName -Destination $androidRes -Recurse -Force
    }
    Push-Location (Join-Path $repoRoot 'src-tauri/gen/android')
    try {
        $appGradle = Join-Path (Get-Location) 'app/build.gradle.kts'
        $nativeFilesApply = 'apply(from = "../../../android/utai-files.gradle.kts")'
        $appGradleText = [IO.File]::ReadAllText($appGradle)
        if (-not $appGradleText.Contains($nativeFilesApply)) {
            [IO.File]::AppendAllText($appGradle, "`n$nativeFilesApply`n", [Text.UTF8Encoding]::new($false))
        }
        $gradleTasks = @(':app:assemble' + $gradleVariant)
        if ($CleanApk) { $gradleTasks = @(':app:clean') + $gradleTasks }
        if ($ReleaseCheck) { $gradleTasks += '-PutaiReleaseCheck=true' }
        & (Join-Path $Workspace '_rt/gradle/gradle-8.14.3/bin/gradle.bat') --no-daemon @gradleTasks
        if ($LASTEXITCODE -ne 0) { throw 'arm64 APK packaging failed' }
    } finally { Pop-Location }
    $apkFile = Join-Path $repoRoot "src-tauri/gen/android/app/build/outputs/apk/arm64/$($Configuration.ToLower())/app-arm64-$($Configuration.ToLower()).apk"
    & 'D:/miniconda3/python.exe' -B (Join-Path $PSScriptRoot 'verify-arm64-apk.py') $apkFile --repo $repoRoot --ffmpeg-config (Join-Path $Workspace '_rt/ff/arm64/src/FFmpeg-n7.1.1/config_components.h') --aapt2 (Join-Path $env:ANDROID_HOME 'build-tools/35.0.0/aapt2.exe')
    if ($LASTEXITCODE -ne 0) { throw 'arm64 APK verification failed' }
    if ($Configuration -eq 'Release') {
        $certificateReport = & (Join-Path $env:ANDROID_HOME 'build-tools/35.0.0/apksigner.bat') verify --verbose --print-certs $apkFile
        if ($LASTEXITCODE -ne 0) { throw 'Release APK signature verification failed' }
        $certificateReport | Write-Host
        if ($certificateReport -match 'CN=Android Debug') { throw 'Release APK uses the Android Debug identity' }
        $badging = & (Join-Path $env:ANDROID_HOME 'build-tools/35.0.0/aapt.exe') dump badging $apkFile
        if ($LASTEXITCODE -ne 0) { throw 'Release APK manifest inspection failed' }
        if ($badging -match '^application-debuggable') { throw 'Release APK unexpectedly enables debugging' }
        $expectedId = if ($ReleaseCheck) { 'com.utaisynthesizer.app.releasecheck' } else { 'com.utaisynthesizer.app' }
        if (-not ($badging -match "^package: name='$([regex]::Escape($expectedId))'")) { throw 'Unexpected Release application ID' }
        if (-not ($badging -match "versionName='$([regex]::Escape($version))'")) { throw 'APK has an unexpected public Android version' }
        if (-not ($badging -match "versionCode='$versionCode'")) { throw 'APK has an unexpected install versionCode' }
        Write-Host "PASS: non-debuggable Release APK, application ID $expectedId"
        if (-not $ReleaseCheck) {
            $releaseDir = Join-Path $repoRoot 'releases'
            New-Item -ItemType Directory -Force -Path $releaseDir | Out-Null
            $releaseFile = Join-Path $releaseDir "UtaiSynthesizer-$version-arm64-v8a-release.apk"
            Copy-Item -LiteralPath $apkFile -Destination $releaseFile -Force
            $hash = (Get-FileHash -LiteralPath $releaseFile -Algorithm SHA256).Hash.ToLowerInvariant()
            [IO.File]::WriteAllText("$releaseFile.sha256", "$hash  $([IO.Path]::GetFileName($releaseFile))`n", [Text.UTF8Encoding]::new($false))
            [IO.File]::WriteAllLines((Join-Path $releaseDir "UtaiSynthesizer-$version-signature.txt"), [string[]]$certificateReport, [Text.UTF8Encoding]::new($false))
            Copy-Item -LiteralPath (Join-Path $repoRoot 'LICENSE'), (Join-Path $repoRoot 'NOTICE.md') -Destination $releaseDir -Force
            $mapping = Join-Path $repoRoot 'src-tauri/gen/android/app/build/outputs/mapping/arm64Release/mapping.txt'
            if (Test-Path -LiteralPath $mapping) { Copy-Item -LiteralPath $mapping -Destination (Join-Path $releaseDir "UtaiSynthesizer-$version-r8-mapping.txt") -Force }
            Write-Host "Release artifact: $releaseFile`nSHA-256: $hash"
        }
    }
} finally {
    Pop-Location
    foreach ($name in $savedProfileEnv.Keys) {
        [Environment]::SetEnvironmentVariable($name, $savedProfileEnv[$name], 'Process')
    }
    foreach ($name in $signingNames) { [Environment]::SetEnvironmentVariable($name, $savedSigningEnv[$name], 'Process') }
}
