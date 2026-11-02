# Dot-source from the build script. Secrets stay outside Git and out of command-line arguments.
function Initialize-UtaiReleaseSigning {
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
    if ((Test-Path -LiteralPath $storeFile) -xor (Test-Path -LiteralPath $secretFile)) {
        throw "Signing files are incomplete in $signingDir. Restore the existing key; do not replace an established release identity."
    }
    if (-not (Test-Path -LiteralPath $storeFile)) {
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
