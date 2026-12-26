# Sign programs, or check their signatures.
#
#   powershell -NoProfile -ExecutionPolicy Bypass -File tools/release/sign.ps1 a.exe b.exe
#   powershell -NoProfile -ExecutionPolicy Bypass -File tools/release/sign.ps1 -Verify a.exe b.exe
#
# UPFIT_SIGN chooses the route. Not set: nothing is signed, one line says so, exit code 0.
# Set but something is missing or fails: exit code 1, so that a release never goes out half signed.
#
#   azure       Azure Artifact Signing (was: Trusted Signing), Public Trust profile
#                 UPFIT_SIGN_ENDPOINT  https://eus.codesigning.azure.net (region of the account)
#                 UPFIT_SIGN_ACCOUNT   account name
#                 UPFIT_SIGN_PROFILE   certificate profile name
#                 UPFIT_SIGN_DLIB      path of x64\Azure.CodeSigning.Dlib.dll (NuGet Microsoft.ArtifactSigning.Client; needs .NET 10)
#                 login: `az login`, or AZURE_TENANT_ID, AZURE_CLIENT_ID, AZURE_CLIENT_SECRET
#   thumbprint  a certificate in the Windows store, also one whose key is on a card or in a cloud
#               (Certum: SimplySign Desktop must be logged in)
#                 UPFIT_SIGN_THUMBPRINT
#   pfx         a certificate file, for tests
#                 UPFIT_SIGN_PFX, UPFIT_SIGN_PFX_PASSWORD
#   signpath    SignPath.io, PowerShell module SignPath
#                 SIGNPATH_ORGANIZATION_ID, SIGNPATH_API_TOKEN, SIGNPATH_PROJECT_SLUG, SIGNPATH_POLICY_SLUG
#
# UPFIT_SIGN_TIMESTAMP replaces the time stamp server ("none" only for tests without a network).
# SIGNTOOL replaces the signtool.exe that is found in the Windows SDK.
param(
    [switch]$Verify,
    [Parameter(ValueFromRemainingArguments = $true)][string[]]$Files
)
$ErrorActionPreference = 'Stop'

function Stop-With([string]$text) { Write-Host "sign: $text"; exit 1 }
function Need([string]$name) {
    $v = [Environment]::GetEnvironmentVariable($name)
    if (-not $v) { Stop-With "UPFIT_SIGN is '$route', but $name is not set" }
    $v
}
function Find-SignTool {
    if ($env:SIGNTOOL) { return $env:SIGNTOOL }
    $c = Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin\10.*\x64\signtool.exe" -ErrorAction SilentlyContinue |
        Sort-Object { [version]$_.Directory.Parent.Name } | Select-Object -Last 1
    if (-not $c) { Stop-With 'signtool.exe was not found. Install the Windows SDK or set SIGNTOOL' }
    $c.FullName
}

$route = $env:UPFIT_SIGN
if (-not $Files) { Stop-With 'no files given' }
$Files = $Files | ForEach-Object {
    if (-not (Test-Path -LiteralPath $_)) { Stop-With "$_ does not exist" }
    (Resolve-Path -LiteralPath $_).ProviderPath
}

if ($Verify) {
    $bad = 0
    foreach ($f in $Files) {
        $s = Get-AuthenticodeSignature -LiteralPath $f
        $stamp = if ($s.TimeStamperCertificate) { 'time stamped' } else { 'NO time stamp' }
        # The logs of GitHub Actions are public. The subject is a person's name and town, so only the issuer there.
        $name = if ($env:GITHUB_ACTIONS) { "issued by $($s.SignerCertificate.Issuer)" } else { $s.SignerCertificate.Subject }
        $who = if ($s.SignerCertificate) { "$name, $stamp" } else { 'no signature' }
        Write-Host "verify: $(Split-Path -Leaf $f): $($s.Status) ($who)"
        if ($s.Status -ne 'Valid' -or -not $s.TimeStamperCertificate) { $bad++ }
    }
    if (-not $route) { Write-Host 'verify: signing is off (UPFIT_SIGN is not set), so nothing is required'; exit 0 }
    if ($bad) { Stop-With "$bad of $($Files.Count) file(s) have no valid, time stamped signature" }
    exit 0
}

if (-not $route) {
    Write-Host "sign: SKIPPED, UPFIT_SIGN is not set. Not signed: $(($Files | Split-Path -Leaf) -join ', ')"
    exit 0
}

if ($route -eq 'signpath') {
    if (-not (Get-Command Submit-SigningRequest -ErrorAction SilentlyContinue)) {
        Stop-With 'the SignPath module is missing: Install-Module SignPath -Scope CurrentUser'
    }
    $a = @{
        OrganizationId = Need 'SIGNPATH_ORGANIZATION_ID'; ApiToken = Need 'SIGNPATH_API_TOKEN'
        ProjectSlug = Need 'SIGNPATH_PROJECT_SLUG'; SigningPolicySlug = Need 'SIGNPATH_POLICY_SLUG'
    }
    foreach ($f in $Files) {
        Submit-SigningRequest @a -InputArtifactPath $f -OutputArtifactPath "$f.signed" -WaitForCompletion -Force
        Move-Item -LiteralPath "$f.signed" -Destination $f -Force
    }
    exit 0
}

$meta = $null
$stamp = 'http://timestamp.digicert.com'
switch ($route) {
    'azure' {
        $dlib = Need 'UPFIT_SIGN_DLIB'
        if (-not (Test-Path -LiteralPath $dlib)) { Stop-With "UPFIT_SIGN_DLIB: $dlib does not exist" }
        $json = @{
            Endpoint = Need 'UPFIT_SIGN_ENDPOINT'; CodeSigningAccountName = Need 'UPFIT_SIGN_ACCOUNT'
            CertificateProfileName = Need 'UPFIT_SIGN_PROFILE'
            # Only the two logins named at the top. The others cost time, and on a GitHub runner, which is a virtual
            # machine in Azure, the managed identity of that machine would be asked.
            ExcludeCredentials = @('ManagedIdentityCredential', 'WorkloadIdentityCredential', 'SharedTokenCacheCredential',
                'VisualStudioCredential', 'VisualStudioCodeCredential', 'AzurePowerShellCredential',
                'AzureDeveloperCliCredential', 'InteractiveBrowserCredential')
        } | ConvertTo-Json
        $meta = [IO.Path]::GetTempFileName()
        [IO.File]::WriteAllText($meta, $json)
        $how = @('/dlib', $dlib, '/dmdf', $meta)
        $stamp = 'http://timestamp.acs.microsoft.com'
    }
    'thumbprint' { $how = @('/sha1', ((Need 'UPFIT_SIGN_THUMBPRINT') -replace '[^0-9A-Fa-f]', '')) }
    'pfx' {
        $how = @('/f', (Need 'UPFIT_SIGN_PFX'))
        if ($env:UPFIT_SIGN_PFX_PASSWORD) { $how += @('/p', $env:UPFIT_SIGN_PFX_PASSWORD) }
    }
    default { Stop-With "UPFIT_SIGN is '$route'. Known: azure, thumbprint, pfx, signpath" }
}
if ($env:UPFIT_SIGN_TIMESTAMP) { $stamp = $env:UPFIT_SIGN_TIMESTAMP }
$time = if ($stamp -eq 'none') { @() } else { @('/tr', $stamp, '/td', 'SHA256') }
$tool = Find-SignTool
try {
    foreach ($f in $Files) {
        # time stamp servers fail now and then
        for ($try = 1; $true; $try++) {
            & $tool sign /q /fd SHA256 @time /d Upfit @how $f
            if ($LASTEXITCODE -eq 0) { break }
            if ($try -ge 3) { Stop-With "signtool failed for $f" }
            Start-Sleep -Seconds (5 * $try)
        }
        Write-Host "sign: $(Split-Path -Leaf $f) signed ($route)"
    }
} finally {
    if ($meta) { Remove-Item -LiteralPath $meta -Force }
}
exit 0
