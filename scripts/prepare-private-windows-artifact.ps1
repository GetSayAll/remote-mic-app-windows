# Download and verify the pinned private Windows application artifact.
#
# The official public release never compiles private source. It downloads the
# immutable binary artifact published on the private repository's release tag,
# verifies its digest/provenance and places the verified executable where the
# Tauri bundler picks it up (target/release/sayall-windows-app.exe).
#
# Public-only builds (CI / contributors) never call this script; they keep
# building the public compatibility layer without any private access.
param(
    [string]$ConfigPath = "",
    [string]$VerificationFile = "",
    [string]$Tag = "",
    [string]$ArchivePath = "",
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
    throw "[private-windows-artifact] $message"
}

function Get-Sha256([string]$path) {
    return (Get-FileHash -Algorithm SHA256 -LiteralPath $path).Hash.ToLowerInvariant()
}

function Require-Property($object, [string]$name, [string]$owner) {
    if (-not ($object.PSObject.Properties.Name -contains $name)) {
        Fail "$owner is missing property $name"
    }
}

if (-not (Test-Path -LiteralPath $ConfigPath -PathType Leaf)) {
    Fail "dependency manifest is missing: $ConfigPath"
}
$config = Get-Content -Raw -Encoding UTF8 -LiteralPath $ConfigPath | ConvertFrom-Json
foreach ($name in @("schemaVersion", "repository", "tag", "version", "hostCommit", "assetName", "sha256")) {
    Require-Property $config $name "dependency manifest"
}
if ([int]$config.schemaVersion -ne 1) { Fail "unsupported dependency manifest schemaVersion: $($config.schemaVersion)" }

$repository = [string]$config.repository
$pinnedTag = [string]$config.tag
$version = [string]$config.version
$hostCommit = [string]$config.hostCommit
$assetName = [string]$config.assetName
$pinnedSha = ([string]$config.sha256).ToLowerInvariant()

if ($repository -notmatch '^[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+$') { Fail "invalid private repository: $repository" }
if ($pinnedTag -notmatch '^windows-app-[0-9]+\.[0-9]+\.[0-9]+$') { Fail "invalid private release tag: $pinnedTag" }
if ($version -notmatch '^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$') { Fail "invalid pinned version: $version" }
if ($pinnedTag -ne "windows-app-$version") { Fail "private tag $pinnedTag does not match pinned version $version" }
if ($hostCommit -notmatch '^[0-9a-f]{40}$') { Fail "invalid hostCommit: $hostCommit" }
if ($assetName -notmatch '^SayAll-Windows-private-[0-9]+\.[0-9]+\.[0-9]+\.zip$') { Fail "invalid assetName: $assetName" }
if ($pinnedSha -notmatch '^[0-9a-f]{64}$') { Fail "invalid pinned sha256: $pinnedSha" }
if ($Tag) {
    if ($Tag -ne "v$version") { Fail "release tag $Tag does not match pinned version $version" }
}

$tauriConfigPath = Join-Path $RepositoryRoot "src-tauri/tauri.conf.json"
if (-not (Test-Path -LiteralPath $tauriConfigPath -PathType Leaf)) {
    Fail "public tauri.conf.json is missing: $tauriConfigPath"
}
$tauriConfig = Get-Content -Raw -Encoding UTF8 -LiteralPath $tauriConfigPath | ConvertFrom-Json
if ([string]$tauriConfig.version -ne $version) {
    Fail "public tauri.conf.json version $($tauriConfig.version) does not match pinned private artifact version $version"
}

# The pinned private artifact was compiled against public hostCommit. Only
# release metadata may have changed in the public tree since then; application
# source, manifests, lockfiles and Tauri config (apart from the version) must
# match exactly so the public release really ships the pinned host source.
& git -C $RepositoryRoot merge-base --is-ancestor $hostCommit HEAD
if ($LASTEXITCODE -ne 0) { Fail "pinned hostCommit $hostCommit is not an ancestor of HEAD" }
$head = (& git -C $RepositoryRoot rev-parse HEAD).Trim()
$changed = @(& git -C $RepositoryRoot diff --name-only "$hostCommit..$head")
if ($LASTEXITCODE -ne 0) { Fail "failed to diff pinned hostCommit against HEAD" }
$exactAllowed = @(
    "config/windows-private-dependency.json",
    "src-tauri/tauri.conf.json",
    ".github/workflows/windows-release.yml",
    "scripts/prepare-private-windows-artifact.ps1",
    "scripts/verify-public-release-boundary.ps1",
    "RELEASING.md",
    "updates.json"
)
$prefixAllowed = @("docs/", "Testing/")
foreach ($path in $changed) {
    if ($exactAllowed -contains $path) { continue }
    $allowedPrefix = $false
    foreach ($prefix in $prefixAllowed) {
        if ($path.StartsWith($prefix)) { $allowedPrefix = $true; break }
    }
    if (-not $allowedPrefix) {
        Fail "public source changed since pinned hostCommit: $path; rebuild the private artifact from the release host commit"
    }
}

$hostTauriText = (& git -C $RepositoryRoot show "${hostCommit}:src-tauri/tauri.conf.json") -join "`n"
if ($LASTEXITCODE -ne 0) { Fail "cannot read tauri.conf.json at pinned hostCommit $hostCommit" }
$hostTauri = $hostTauriText | ConvertFrom-Json
$currentTauri = Get-Content -Raw -Encoding UTF8 -LiteralPath $tauriConfigPath | ConvertFrom-Json
$hostTauri.PSObject.Properties.Remove("version")
$currentTauri.PSObject.Properties.Remove("version")
if (($hostTauri | ConvertTo-Json -Depth 20 -Compress) -ne ($currentTauri | ConvertTo-Json -Depth 20 -Compress)) {
    Fail "tauri.conf.json changed since pinned hostCommit beyond version; rebuild the private artifact from the release host commit"
}

$tempRoot = Join-Path ([IO.Path]::GetTempPath()) ("sayall-private-windows-" + [Guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Force -Path $tempRoot | Out-Null
try {
    $zipPath = Join-Path $tempRoot $assetName
    if ($ArchivePath) {
        if (-not (Test-Path -LiteralPath $ArchivePath -PathType Leaf)) { Fail "local archive is missing: $ArchivePath" }
        Copy-Item -LiteralPath $ArchivePath -Destination $zipPath -Force
    } else {
        if ([string]::IsNullOrWhiteSpace($env:GH_TOKEN)) {
            Fail "GH_TOKEN is required to read the pinned private release artifact"
        }
        if (-not (Get-Command gh -ErrorAction SilentlyContinue)) { Fail "gh CLI is required" }
        & gh release download $pinnedTag --repo $repository --pattern $assetName --dir $tempRoot --clobber
        if ($LASTEXITCODE -ne 0) { Fail "failed to download $assetName from $repository release $pinnedTag" }
    }

    $actualSha = Get-Sha256 $zipPath
    if ($actualSha -ne $pinnedSha) {
        Fail "private artifact sha256 mismatch: expected $pinnedSha, got $actualSha"
    }

    $extractDir = Join-Path $tempRoot "extract"
    Expand-Archive -LiteralPath $zipPath -DestinationPath $extractDir -Force
    $entries = @(Get-ChildItem -LiteralPath $extractDir -Recurse -Force)
    foreach ($entry in $entries) {
        if ($entry.PSIsContainer) { Fail "unexpected directory inside private artifact: $($entry.Name)" }
        if ($entry.Name -ne "sayall-windows-app.exe" -and $entry.Name -ne "provenance.json" -and $entry.Name -ne "bundle-overrides.json") {
            Fail "unexpected file inside private artifact: $($entry.Name)"
        }
    }
    $extractedExe = Join-Path $extractDir "sayall-windows-app.exe"
    $extractedProvenance = Join-Path $extractDir "provenance.json"
    $extractedOverrides = Join-Path $extractDir "bundle-overrides.json"
    if (-not (Test-Path -LiteralPath $extractedExe -PathType Leaf)) { Fail "private artifact is missing sayall-windows-app.exe" }
    if (-not (Test-Path -LiteralPath $extractedProvenance -PathType Leaf)) { Fail "private artifact is missing provenance.json" }
    if (-not (Test-Path -LiteralPath $extractedOverrides -PathType Leaf)) { Fail "private artifact is missing bundle-overrides.json" }

    $provenance = Get-Content -Raw -Encoding UTF8 -LiteralPath $extractedProvenance | ConvertFrom-Json
    foreach ($name in @("schemaVersion", "product", "version", "channel", "membershipEnvironment", "publicHostCommit", "exe", "bundleOverrides", "assertions", "frontendFiles")) {
        Require-Property $provenance $name "provenance"
    }
    if ([int]$provenance.schemaVersion -ne 1) { Fail "unsupported provenance schemaVersion: $($provenance.schemaVersion)" }
    if ([string]$provenance.product -ne "SayAll Windows") { Fail "unexpected provenance product: $($provenance.product)" }
    if ([string]$provenance.version -ne $version) { Fail "provenance version $($provenance.version) does not match pinned version $version" }
    if ([string]$provenance.channel -ne "release") { Fail "private artifact must be built with release channel" }
    if ([string]$provenance.membershipEnvironment -ne "production") { Fail "private artifact must target the production membership environment" }
    if ([string]$provenance.publicHostCommit -ne $hostCommit) { Fail "provenance host commit does not match pinned hostCommit" }

    $assertions = $provenance.assertions
    foreach ($name in @("sourceRevisionEmbedded", "frontendEmbedded", "clientProofKeyEmbedded", "sentryDsnEmbedded", "diagnosticPublicKeyEmbedded")) {
        Require-Property $assertions $name "provenance assertions"
        if ($assertions.PSObject.Properties[$name].Value -ne $true) {
            Fail "provenance assertion $name must be true"
        }
    }

    Require-Property $provenance.exe "fileName" "provenance exe"
    Require-Property $provenance.exe "sha256" "provenance exe"
    Require-Property $provenance.exe "sizeBytes" "provenance exe"
    if ([string]$provenance.exe.fileName -ne "sayall-windows-app.exe") { Fail "unexpected provenance exe fileName" }

    $exeBytes = [IO.File]::ReadAllBytes($extractedExe)
    $exeSha = Get-Sha256 $extractedExe
    if ([long]$provenance.exe.sizeBytes -ne $exeBytes.Length) { Fail "private exe size does not match provenance" }
    if (([string]$provenance.exe.sha256).ToLowerInvariant() -ne $exeSha) { Fail "private exe sha256 does not match provenance" }

    $frontendFiles = @($provenance.frontendFiles)
    if ($frontendFiles.Count -eq 0) { Fail "provenance frontendFiles is empty" }
    $exeLatin1 = [Text.Encoding]::GetEncoding(28591).GetString($exeBytes)
    $exeUtf8 = [Text.Encoding]::UTF8.GetString($exeBytes)
    if (-not $exeLatin1.Contains($hostCommit)) {
        Fail "private exe does not embed source_revision=$hostCommit"
    }
    foreach ($file in $frontendFiles) {
        if ($file -isnot [string] -or [string]::IsNullOrWhiteSpace($file)) { Fail "invalid frontend file entry in provenance" }
        if ($exeUtf8.IndexOf([string]$file, [StringComparison]::Ordinal) -lt 0) {
            Fail "private exe is missing embedded frontend resource: $file"
        }
    }

    $targetDir = Join-Path $RepositoryRoot "target/release"
    New-Item -ItemType Directory -Force -Path $targetDir | Out-Null
    $targetExe = Join-Path $targetDir "sayall-windows-app.exe"
    Copy-Item -LiteralPath $extractedExe -Destination $targetExe -Force

    # Private-only bundle overrides (for example the .sayall file association)
    # are merged by `tauri bundle --config`; only bundle.fileAssociations may be
    # carried this way.
    Require-Property $provenance.bundleOverrides "fileName" "provenance bundleOverrides"
    Require-Property $provenance.bundleOverrides "sha256" "provenance bundleOverrides"
    if ([string]$provenance.bundleOverrides.fileName -ne "bundle-overrides.json") { Fail "unexpected bundleOverrides fileName" }
    $overridesSha = Get-Sha256 $extractedOverrides
    if (([string]$provenance.bundleOverrides.sha256).ToLowerInvariant() -ne $overridesSha) {
        Fail "bundle-overrides.json sha256 does not match provenance"
    }
    $overrides = Get-Content -Raw -Encoding UTF8 -LiteralPath $extractedOverrides | ConvertFrom-Json
    $overrideTopNames = @($overrides.PSObject.Properties.Name)
    if ($overrideTopNames.Count -ne 1 -or $overrideTopNames[0] -ne "bundle") {
        Fail "bundle-overrides.json may only contain bundle configuration"
    }
    Require-Property $overrides.bundle "fileAssociations" "bundle-overrides.json"
    $bundleNames = @($overrides.bundle.PSObject.Properties.Name)
    if ($bundleNames.Count -ne 1 -or $bundleNames[0] -ne "fileAssociations") {
        Fail "bundle-overrides.json may only set bundle.fileAssociations"
    }
    $associations = @($overrides.bundle.fileAssociations)
    if ($associations.Count -eq 0) { Fail "bundle-overrides.json fileAssociations is empty" }
    foreach ($association in $associations) {
        Require-Property $association "ext" "fileAssociations entry"
        if (@($association.ext).Count -eq 0) { Fail "fileAssociations entry has empty ext list" }
    }
    $targetOverrides = Join-Path $RepositoryRoot "target/private-windows-bundle-overrides.json"
    Copy-Item -LiteralPath $extractedOverrides -Destination $targetOverrides -Force

    $verification = [ordered]@{
        schemaVersion = 1
        version = $version
        hostCommit = $hostCommit
        assetName = $assetName
        assetSha256 = $actualSha
        exeSha256 = $exeSha
        exeSizeBytes = $exeBytes.Length
        bundleOverridesSha256 = $overridesSha
        frontendFiles = $frontendFiles
    }
    $verificationDir = Split-Path -Parent $VerificationFile
    if ($verificationDir) { New-Item -ItemType Directory -Force -Path $verificationDir | Out-Null }
    $utf8NoBom = New-Object System.Text.UTF8Encoding($false)
    [IO.File]::WriteAllText($VerificationFile, ($verification | ConvertTo-Json -Depth 6), $utf8NoBom)

    Write-Host "[private-windows-artifact] verified $assetName ($actualSha)"
    Write-Host "[private-windows-artifact] version=$version hostCommit=$hostCommit exeSha256=$exeSha frontendFiles=$($frontendFiles.Count)"
    Write-Host "[private-windows-artifact] staged $targetExe"
} finally {
    Remove-Item -LiteralPath $tempRoot -Recurse -Force -ErrorAction SilentlyContinue
}
