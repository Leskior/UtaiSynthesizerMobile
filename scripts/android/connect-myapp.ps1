param(
    [Parameter(Mandatory = $true)][string]$AdbPath,
    [ValidateRange(1, 65535)][int]$ServerPort = 5038,
    [string]$Endpoint = '127.0.0.1:5555'
)
$ErrorActionPreference = 'Stop'
$AdbPath = (Resolve-Path -LiteralPath $AdbPath).Path

# Use an independent server; do not kill or replace the SDK's server on 5037.
& $AdbPath -P $ServerPort start-server
if ($LASTEXITCODE -ne 0) { throw 'Could not start the ADB server.' }
& $AdbPath -P $ServerPort connect $Endpoint
$devices = @(& $AdbPath -P $ServerPort devices -l)
if ($LASTEXITCODE -ne 0) { throw 'Could not query ADB devices.' }
$devices | Write-Output
$devicePattern = '^' + [regex]::Escape($Endpoint) + '\s+device(?:\s|$)'
if (-not ($devices -match $devicePattern)) {
    # A connection made before enabling debugging can retain its offline state.
    & $AdbPath -P $ServerPort disconnect $Endpoint
    & $AdbPath -P $ServerPort connect $Endpoint
    $devices = @(& $AdbPath -P $ServerPort devices -l)
    if ($LASTEXITCODE -ne 0) { throw 'Could not query ADB devices after reconnecting.' }
    $devices | Write-Output
}
if (-not ($devices -match $devicePattern)) {
    throw 'ADB is not ready. In MyApp settings, click Performance 7 times rapidly, enable Developer mode > adb debugging, and save. Accept any authorization dialog manually, then rerun.'
}

foreach ($query in @(
    @('id'),
    @('getprop', 'ro.build.version.release'),
    @('getprop', 'ro.product.cpu.abilist'),
    @('getprop', 'ro.dalvik.vm.native.bridge'),
    @('pm', 'path', 'com.utaisynthesizer.app')
)) {
    Write-Output ('> shell ' + ($query -join ' '))
    & $AdbPath -P $ServerPort -s $Endpoint shell @query
    if ($LASTEXITCODE -ne 0) { throw ('ADB shell query failed: ' + ($query -join ' ')) }
}
