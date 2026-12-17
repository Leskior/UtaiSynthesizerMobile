# Dot-source from the build script. Secrets stay outside Git and out of command-line arguments.
function Assert-UtaiReleaseSigningIdentity {
    # Published 0.12.4 / 0.12.4.1 certificate. A replacement key cannot update those installs.
    $expected = 'ac2a79121f19d65b4819b7dfdfdbf2a641f7b25d5fd9b83e76c311b1a2cdbcda'
    $certificateFile = Join-Path $env:TEMP ("utai-certificate-" + [guid]::NewGuid().ToString('N') + '.der')
    # keytool writes the successful certificate-export notice to stderr on Windows.
    # Use its exit code and verify the certificate hash below.
    $ErrorActionPreference = 'Continue'
    try {
        $report = & (Join-Path $env:JAVA_HOME 'bin/keytool.exe') -exportcert -keystore $env:UTAI_ANDROID_STORE_FILE -alias $env:UTAI_ANDROID_KEY_ALIAS -storepass:env UTAI_ANDROID_STORE_PASSWORD -file $certificateFile 2>&1
        if ($LASTEXITCODE -ne 0) { throw 'Cannot inspect release signing certificate.' }
        $actual = (Get-FileHash -LiteralPath $certificateFile -Algorithm SHA256).Hash.ToLowerInvariant()
        if ($actual -ne $expected) {
            throw 'Release certificate differs from the published app. Restore the original release key. Use -ReleaseCheck only for an isolated test package; do not replace or uninstall the published app.'
        }
    } finally {
        if (Test-Path -LiteralPath $certificateFile) { Remove-Item -LiteralPath $certificateFile }
    }
}

function Initialize-UtaiReleaseSigning {
    param([switch]$AllowNewIdentity)
    $provided = @($env:UTAI_ANDROID_STORE_FILE, $env:UTAI_ANDROID_STORE_PASSWORD, $env:UTAI_ANDROID_KEY_ALIAS, $env:UTAI_ANDROID_KEY_PASSWORD)
    $providedCount = @($provided | Where-Object { -not [string]::IsNullOrEmpty($_) }).Count
    if ($providedCount -eq 4) {
        if (-not (Test-Path -LiteralPath $env:UTAI_ANDROID_STORE_FILE -PathType Leaf)) { throw 'Configured release keystore does not exist.' }
        Write-Host 'Using the explicitly configured release signing identity.'
        return
    }
    if ($providedCount -ne 0) { throw 'Set all four UTAI_ANDROID signing variables, or leave all unset for local DPAPI signing.' }
    $signingDir = Join-Path $env:LOCALAPPDATA 'UtaiSynthesizer/signing'
    $storeFile = Join-Path $signingDir 'utai-android-release.p12'
    $secretFile = Join-Path $signingDir 'credentials.dpapi'
    $entropy = [Text.Encoding]::UTF8.GetBytes('UtaiSynthesizer Android signing v1')
    # Windows PowerShell may not load the DPAPI assembly until it is explicitly requested.
    Add-Type -AssemblyName System.Security
    if ((Test-Path -LiteralPath $storeFile) -xor (Test-Path -LiteralPath $secretFile)) {
        throw "Signing files are incomplete in $signingDir. Restore the existing key; do not replace an established release identity."
    }
    if (-not (Test-Path -LiteralPath $storeFile)) {
        if (-not $AllowNewIdentity) {
            throw "Release signing key is missing in $signingDir. Restore the original key and credentials; new keys are only allowed for an isolated ReleaseCheck build."
        }
        New-Item -ItemType Directory -Force -Path $signingDir | Out-Null
        $identity = [Security.Principal.WindowsIdentity]::GetCurrent().User
        $acl = [Security.AccessControl.DirectorySecurity]::new()
        $acl.SetOwner($identity)
        $acl.SetAccessRuleProtection($true, $false)
        $rule = [Security.AccessControl.FileSystemAccessRule]::new($identity, 'FullControl', 'ContainerInherit,ObjectInherit', 'None', 'Allow')
        $acl.AddAccessRule($rule)
        Set-Acl -LiteralPath $signingDir -AclObject $acl
        $password = [Convert]::ToBase64String([Security.Cryptography.RandomNumberGenerator]::GetBytes(32))
        $env:UTAI_ANDROID_STORE_PASSWORD = $password
        try {
            & (Join-Path $env:JAVA_HOME 'bin/keytool.exe') -genkeypair -noprompt -keystore $storeFile -storetype PKCS12 -alias utai-release -keyalg RSA -keysize 3072 -sigalg SHA256withRSA -validity 10000 -dname 'CN=UtaiSynthesizer Android, O=UtaiSynthesizer' -storepass:env UTAI_ANDROID_STORE_PASSWORD -keypass:env UTAI_ANDROID_STORE_PASSWORD
            if ($LASTEXITCODE -ne 0) { throw 'Release signing key creation failed' }
            $protected = [Security.Cryptography.ProtectedData]::Protect([Text.Encoding]::UTF8.GetBytes($password), $entropy, [Security.Cryptography.DataProtectionScope]::CurrentUser)
            [IO.File]::WriteAllBytes($secretFile, $protected)
        } finally { Remove-Item Env:UTAI_ANDROID_STORE_PASSWORD -ErrorAction SilentlyContinue }
    }
    $password = [Text.Encoding]::UTF8.GetString([Security.Cryptography.ProtectedData]::Unprotect([IO.File]::ReadAllBytes($secretFile), $entropy, [Security.Cryptography.DataProtectionScope]::CurrentUser))
    $env:UTAI_ANDROID_STORE_FILE = $storeFile
    $env:UTAI_ANDROID_KEY_ALIAS = 'utai-release'
    $env:UTAI_ANDROID_STORE_PASSWORD = $password
    $env:UTAI_ANDROID_KEY_PASSWORD = $password
    Write-Host "Release signing key: $storeFile (password protected with Windows DPAPI)"
}
