# Public-repository boundary check.
#
# The private Windows build injects sayall-windows-membership,
# sayall-windows-remote and sayall-windows-diagnostics into a composed tree.
# Those crates, their request-proof header, their Sentry transport and their
# intermediate artifacts must never enter this public repository, its CI
# artifacts or its release assets.
$ErrorActionPreference = "Stop"

$repositoryRoot = Split-Path -Parent $PSScriptRoot
$forbiddenCrates = @(
    "sayall-windows-membership",
    "sayall-windows-remote",
    "sayall-windows-diagnostics"
)
$forbiddenMarkers = @(
    "x-sayall-proof",
    "sayall-windows-membership",
    "sayall-windows-remote",
    "sayall-windows-diagnostics",
    "sayall_client_proof_key",
    "sayall_sentry_dsn",
    "sentry-core",
    "sentry_core"
)

# A public manifest must not declare a private crate, even transitively.
foreach ($relative in @("Cargo.toml", "Cargo.lock", "src-tauri/Cargo.toml", "package.json", "pnpm-lock.yaml")) {
    $path = Join-Path $repositoryRoot $relative
    if (-not (Test-Path -LiteralPath $path -PathType Leaf)) { continue }
    $text = Get-Content -Raw -Encoding UTF8 $path
    foreach ($crate in $forbiddenCrates) {
        if ($text -match [regex]::Escape($crate)) {
            throw "Private crate $crate appears in $relative"
        }
    }
    foreach ($marker in @("sentry-core", "sentry_core", "@sentry/")) {
        if ($text -match [regex]::Escape($marker)) {
            throw "Sentry dependency marker $marker appears in $relative"
        }
    }
}
Write-Host "Verified public manifests contain no private crate"

# The application executable is the strongest signal: private code or a proof
# key would leave its marker in the binary. A UTF-8 marker maps byte for byte
# through Latin-1, so no encoding conversion can hide it.
$applicationPath = Join-Path $repositoryRoot "target/release/sayall-windows-app.exe"
if (-not (Test-Path -LiteralPath $applicationPath -PathType Leaf)) {
    throw "Release application executable is missing: $applicationPath"
}
$binaryText = [System.Text.Encoding]::GetEncoding(28591).GetString(
    [System.IO.File]::ReadAllBytes($applicationPath)
).ToLowerInvariant()
foreach ($marker in $forbiddenMarkers) {
    if ($binaryText.Contains($marker)) {
        throw "Private marker $marker appears in the public executable: $applicationPath"
    }
}
Write-Host "Verified public executable contains no private marker"

# CI and release assets are upload surfaces. Intermediate Rust outputs and the
# composition manifest identify a private build and must never travel with them.
$forbiddenExtensions = @(".rlib", ".rmeta", ".pdb", ".d")
foreach ($relativeRoot in @("artifacts/windows-preview", "artifacts/windows-release")) {
    $root = Join-Path $repositoryRoot $relativeRoot
    if (-not (Test-Path -LiteralPath $root -PathType Container)) { continue }
    Get-ChildItem -LiteralPath $root -Recurse -File | ForEach-Object {
        $extension = [System.IO.Path]::GetExtension($_.Name).ToLowerInvariant()
        if ($forbiddenExtensions -contains $extension) {
            throw "Private build artifact $($_.FullName) is about to be uploaded"
        }
        if ($_.Name -eq "private-component.json") {
            throw "Composition manifest $($_.FullName) is about to be uploaded"
        }
    }
    $targetDirectories = @(Get-ChildItem -LiteralPath $root -Recurse -Directory | Where-Object { $_.Name -eq "target" })
    if ($targetDirectories.Count -ne 0) {
        throw "A target directory is about to be uploaded: $($targetDirectories[0].FullName)"
    }
}
Write-Host "Verified upload surfaces contain no private build artifact"
Write-Host "Public repository boundary passed"
