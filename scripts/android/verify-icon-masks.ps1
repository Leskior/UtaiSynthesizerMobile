param(
    [Parameter(Mandatory)][string]$Apk,
    [Parameter(Mandatory)][string]$AdbPath,
    [string]$Serial = '127.0.0.1:5555',
    [int]$AdbPort = 5038,
    [string]$AndroidSdk = $env:ANDROID_HOME,
    [string]$JavaPath = $env:JAVA_HOME,
    [string]$OutputDir = (Join-Path $env:TEMP ('utai-icons-' + [guid]::NewGuid().ToString('N')))
)
$ErrorActionPreference = 'Stop'
$apkPath = (Resolve-Path -LiteralPath $Apk).Path
New-Item -ItemType Directory -Force -Path $OutputDir | Out-Null
$OutputDir = (Resolve-Path -LiteralPath $OutputDir).Path
$androidJar = Join-Path $AndroidSdk 'platforms/android-36/android.jar'
& (Join-Path $JavaPath 'bin/javac.exe') -source 8 -target 8 -classpath $androidJar -d $OutputDir (Join-Path $PSScriptRoot 'IconMaskProbe.java')
if ($LASTEXITCODE -ne 0) { throw 'Icon probe compilation failed' }
$classes = @(Get-ChildItem -LiteralPath $OutputDir -Filter 'IconMaskProbe*.class' | ForEach-Object FullName)
& (Join-Path $AndroidSdk 'build-tools/35.0.0/d8.bat') --lib $androidJar --output $OutputDir @classes
if ($LASTEXITCODE -ne 0) { throw 'Icon probe dex conversion failed' }
$probeJar = Join-Path $OutputDir 'probe.jar'
& (Join-Path $JavaPath 'bin/jar.exe') cf $probeJar -C $OutputDir classes.dex
if ($LASTEXITCODE -ne 0) { throw 'Icon probe jar creation failed' }
$deviceDir = '/data/local/tmp/utai-icons-' + [guid]::NewGuid().ToString('N')
$adbArgs = @('-P', $AdbPort, '-s', $Serial)
& $AdbPath @adbArgs shell mkdir -p $deviceDir
if ($LASTEXITCODE -ne 0) { throw 'Cannot create device probe directory' }
& $AdbPath @adbArgs push $probeJar "$deviceDir/probe.jar"
if ($LASTEXITCODE -ne 0) { throw 'Cannot push probe' }
& $AdbPath @adbArgs push $apkPath "$deviceDir/app.apk"
if ($LASTEXITCODE -ne 0) { throw 'Cannot push APK' }
$json = & $AdbPath @adbArgs shell "CLASSPATH=$deviceDir/probe.jar app_process /system/bin IconMaskProbe $deviceDir/app.apk $deviceDir/images checked"
if ($LASTEXITCODE -ne 0) { throw 'Native icon probe failed' }
$report = $json -join "`n" | ConvertFrom-Json
[IO.File]::WriteAllText((Join-Path $OutputDir 'report.json'), ($report | ConvertTo-Json -Depth 8), [Text.UTF8Encoding]::new($false))
& $AdbPath @adbArgs pull "$deviceDir/images" $OutputDir
if ($LASTEXITCODE -ne 0) { throw 'Cannot retrieve native icon renders' }
if ($report.cases.Count -ne 16 -or @($report.cases | Where-Object { $_.clippedPixels -ne 0 -or $_.artworkPixels -eq 0 }).Count -ne 0) {
    throw "Launcher artwork is missing or clipped; inspect $OutputDir/report.json"
}
Write-Host "PASS: Android drawable rendering, 4 sizes x 4 masks, zero artwork pixels clipped. Evidence: $OutputDir"
