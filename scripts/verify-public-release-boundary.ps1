# Boundary checks for the official (full-feature) public Windows release.
#
# Public-only builds keep using verify-public-boundary.ps1 in CI. The official
# public release consumes a verified private binary artifact, so this script
# checks that:
#   - the executable that was bundled is still byte-identical to the pinned
#     private artifact (no in-place patching of the private binary),
#   - its embedded host revision and frontend resources match the provenance,
#   - the upload surface contains only the four expected release assets and
#     never private source/debug/intermediate files.
param(
    [string]$ConfigPath = "",
    [string]$VerificationFile = "",
    [string]$RepositoryRoot = ""
)

$ErrorActionPreference = "Stop"
Set-StrictMode -Version Latest
try { [Console]::OutputEncoding = [System.Text.Encoding]::UTF8 } catch {}

if ([string]::IsNullOrWhiteSpace($RepositoryRoot)) {
    $RepositoryRoot = Split-Path -Parent $PSScriptRoot
}
if ([string]::IsNullOrWhiteSpace($ConfigPath)) {
    $ConfigPath = Join-Path $RepositoryRoot "config/windows-private-dependency.json"
}
if ([string]::IsNullOrWhiteSpace($VerificationFile)) {
    $VerificationFile = Join-Path $RepositoryRoot "target/private-windows-artifact-verification.json"
}

function Fail([string]$message) {
    throw "[public-release-boundary] $message"
}

function Get-Sha256([string]$path) {
    return (Get-FileHash -Algorithm SHA256 -LiteralPath $path).Hash.ToLowerInvariant()
}

if (-not (Test-Path -LiteralPath $ConfigPath -PathType Leaf)) { Fail "dependency manifest is missing: $ConfigPath" }
if (-not (Test-Path -LiteralPath $VerificationFile -PathType Leaf)) { Fail "artifact verification file is missing: $VerificationFile" }
$config = Get-Content -Raw -Encoding UTF8 -LiteralPath $ConfigPath | ConvertFrom-Json
$verification = Get-Content -Raw -Encoding UTF8 -LiteralPath $VerificationFile | ConvertFrom-Json

$version = [string]$config.version
$hostCommit = [string]$config.hostCommit
if ([string]$verification.version -ne $version) { Fail "verification version does not match dependency manifest" }
if ([string]$verification.hostCommit -ne $hostCommit) { Fail "verification hostCommit does not match dependency manifest" }
if (-not ($verification.PSObject.Properties.Name -contains "bundleOverridesSha256")) {
    Fail "verification is missing bundleOverridesSha256"
}
$overridesPath = Join-Path $RepositoryRoot "target/private-windows-bundle-overrides.json"
if (-not (Test-Path -LiteralPath $overridesPath -PathType Leaf)) { Fail "private bundle overrides are missing: $overridesPath" }
if ((Get-Sha256 $overridesPath) -ne ([string]$verification.bundleOverridesSha256).ToLowerInvariant()) {
    Fail "private bundle overrides were modified after verification"
}

$exePath = Join-Path $RepositoryRoot "target/release/sayall-windows-app.exe"
if (-not (Test-Path -LiteralPath $exePath -PathType Leaf)) { Fail "release executable is missing: $exePath" }
$exeSha = Get-Sha256 $exePath
if ($exeSha -ne ([string]$verification.exeSha256).ToLowerInvariant()) {
    Fail "release executable was modified after private artifact verification (expected $($verification.exeSha256), got $exeSha)"
}
$exeBytes = [IO.File]::ReadAllBytes($exePath)
$exeLatin1 = [Text.Encoding]::GetEncoding(28591).GetString($exeBytes)
$exeUtf8 = [Text.Encoding]::UTF8.GetString($exeBytes)
if (-not $exeLatin1.Contains($hostCommit)) { Fail "release executable does not embed pinned host commit $hostCommit" }
$frontendFiles = @($verification.frontendFiles)
if ($frontendFiles.Count -eq 0) { Fail "verification frontendFiles is empty" }
foreach ($file in $frontendFiles) {
    if ($exeUtf8.IndexOf([string]$file, [StringComparison]::Ordinal) -lt 0) {
        Fail "release executable is missing embedded frontend resource: $file"
    }
}

$assetDir = Join-Path $RepositoryRoot "artifacts/windows-release"
if (-not (Test-Path -LiteralPath $assetDir -PathType Container)) { Fail "release asset staging directory is missing: $assetDir" }
$installerName = "SayAll-Windows-$version-x64-setup.exe"
$expectedNames = @("latest.json", $installerName, "$installerName.sig", "SHA256SUMS.txt")
$entries = @(Get-ChildItem -LiteralPath $assetDir -Recurse -Force)
$forbiddenExtensions = @(".rlib", ".rmeta", ".pdb", ".d", ".zip")
foreach ($entry in $entries) {
    if ($entry.PSIsContainer) { Fail "unexpected directory in release upload surface: $($entry.FullName)" }
    if ($expectedNames -notcontains $entry.Name) { Fail "unexpected file in release upload surface: $($entry.Name)" }
    $extension = [IO.Path]::GetExtension($entry.Name).ToLowerInvariant()
    if ($forbiddenExtensions -contains $extension) { Fail "forbidden build artifact in release upload surface: $($entry.Name)" }
    if ($entry.Name -eq "private-component.json") { Fail "composition manifest must never be uploaded" }
}
foreach ($name in $expectedNames) {
    if (-not (Test-Path -LiteralPath (Join-Path $assetDir $name) -PathType Leaf)) {
        Fail "expected release asset is missing: $name"
    }
}

$checksumLines = @(Get-Content -Encoding UTF8 -LiteralPath (Join-Path $assetDir "SHA256SUMS.txt") | Where-Object { $_.Trim().Length -gt 0 })
if ($checksumLines.Count -ne 2) { Fail "SHA256SUMS.txt must list exactly the installer and its signature" }
foreach ($line in $checksumLines) {
    if ($line -notmatch '^([0-9a-f]{64})\s+\*?(.+)$') { Fail "invalid SHA256SUMS.txt line: $line" }
    $expectedHash = $Matches[1]
    $fileName = $Matches[2]
    $filePath = Join-Path $assetDir $fileName
    if (-not (Test-Path -LiteralPath $filePath -PathType Leaf)) { Fail "SHA256SUMS.txt references missing file: $fileName" }
    $actualHash = Get-Sha256 $filePath
    if ($actualHash -ne $expectedHash) { Fail "SHA256SUMS.txt hash mismatch for $fileName" }
}

$latest = Get-Content -Raw -Encoding UTF8 -LiteralPath (Join-Path $assetDir "latest.json") | ConvertFrom-Json
if ([string]$latest.version -ne $version) { Fail "latest.json version does not match pinned release version" }
$platform = $latest.platforms.PSObject.Properties["windows-x86_64"].Value
if ($null -eq $platform) { Fail "latest.json is missing windows-x86_64 platform" }
$expectedUrlTail = "/releases/download/v$version/$installerName"
if (-not ([string]$platform.url).EndsWith($expectedUrlTail)) { Fail "latest.json download URL does not point at the public release asset" }
$sigText = (Get-Content -Raw -Encoding UTF8 -LiteralPath (Join-Path $assetDir "$installerName.sig")).Trim()
if ([string]$platform.signature -ne $sigText) { Fail "latest.json signature does not match the installer .sig asset" }

Write-Host "[public-release-boundary] verified release assets: $($expectedNames -join ', ')"
Write-Host "[public-release-boundary] verified private executable hash unchanged after bundling ($exeSha)"
Write-Host "[public-release-boundary] verified embedded host revision, $($frontendFiles.Count) frontend resources and updater manifest"
Write-Host "Public official release boundary passed"
