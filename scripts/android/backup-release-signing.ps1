param([Parameter(Mandatory)][string]$Destination)
$ErrorActionPreference = 'Stop'
# Run in an interactive terminal. The portable backup uses a password chosen by its owner.
$source = Join-Path $env:LOCALAPPDATA 'UtaiSynthesizer/signing/utai-android-release.p12'
if (-not (Test-Path -LiteralPath $source)) { throw 'No release signing key exists on this account.' }
$destinationPath = [IO.Path]::GetFullPath($Destination)
if (Test-Path -LiteralPath $destinationPath) { throw 'Backup destination already exists; refusing to overwrite.' }
$backupPassword = Read-Host 'Password for portable signing backup (at least 12 characters)' -AsSecureString
$pointer = [Runtime.InteropServices.Marshal]::SecureStringToBSTR($backupPassword)
$names = @('UTAI_ANDROID_STORE_FILE', 'UTAI_ANDROID_STORE_PASSWORD', 'UTAI_ANDROID_KEY_ALIAS', 'UTAI_ANDROID_KEY_PASSWORD', 'UTAI_BACKUP_PASSWORD')
$saved = @{}
foreach ($name in $names) { $saved[$name] = [Environment]::GetEnvironmentVariable($name, 'Process') }
try {
    $env:UTAI_BACKUP_PASSWORD = [Runtime.InteropServices.Marshal]::PtrToStringBSTR($pointer)
    if ($env:UTAI_BACKUP_PASSWORD.Length -lt 12) { throw 'Use at least 12 characters for the backup password.' }
    foreach ($name in $names | Where-Object { $_ -ne 'UTAI_BACKUP_PASSWORD' }) { [Environment]::SetEnvironmentVariable($name, $null, 'Process') }
    . (Join-Path $PSScriptRoot 'release-signing.ps1')
    Initialize-UtaiReleaseSigning
    $keytool = if ($env:JAVA_HOME) { Join-Path $env:JAVA_HOME 'bin/keytool.exe' } else { 'keytool.exe' }
    & $keytool -importkeystore -noprompt -srckeystore $source -srcstoretype PKCS12 -srcalias utai-release -srcstorepass:env UTAI_ANDROID_STORE_PASSWORD -destkeystore $destinationPath -deststoretype PKCS12 -destalias utai-release -deststorepass:env UTAI_BACKUP_PASSWORD -destkeypass:env UTAI_BACKUP_PASSWORD
    if ($LASTEXITCODE -ne 0) { throw 'Portable backup failed.' }
    Write-Host "Portable signing backup created: $destinationPath. Keep its password separately."
} finally {
    [Runtime.InteropServices.Marshal]::ZeroFreeBSTR($pointer)
    $backupPassword.Dispose()
    foreach ($name in $names) { [Environment]::SetEnvironmentVariable($name, $saved[$name], 'Process') }
}
