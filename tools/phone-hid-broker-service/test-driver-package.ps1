param([Parameter(Mandatory = $true)][string]$SourceDir)
$ErrorActionPreference = "Stop"
Set-StrictMode -Version Latest
$verifier = Join-Path $PSScriptRoot "verify-driver-package.ps1"
& $verifier -SourceDir $SourceDir -VerifyKernelSignature
$directory = Join-Path $env:TEMP ("sayall-driver-tests-" + [Guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Path (Join-Path $directory "licenses") | Out-Null
foreach ($name in @("HIDMaestro.Core.dll", "licenses\LICENSE", "licenses\THIRD-PARTY-NOTICES.txt")) {
    Copy-Item -LiteralPath (Join-Path $SourceDir $name) -Destination (Join-Path $directory $name)
}
foreach ($case in @("missing-notices", "tampered-sdk", "untrusted-catalog", "wrong-publisher", "kernel-policy-failure")) {
    & {
        $expected = ""
        switch ($case) {
            "missing-notices" {
                Move-Item (Join-Path $directory "licenses\THIRD-PARTY-NOTICES.txt") (Join-Path $directory "notices-backup")
                $expected = "Missing pinned payload"
            }
            "tampered-sdk" {
                $path = Join-Path $directory "HIDMaestro.Core.dll"
                $bytes = [IO.File]::ReadAllBytes($path)
                $bytes[0] = $bytes[0] -bxor 1
                [IO.File]::WriteAllBytes($path, $bytes)
                $expected = "payload mismatch"
            }
            "untrusted-catalog" {
                function Get-AuthenticodeSignature { [pscustomobject]@{ Status = "NotSigned"; SignerCertificate = $null } }
                $expected = "valid Microsoft hardware publisher signature"
            }
            "wrong-publisher" {
                function Get-AuthenticodeSignature { [pscustomobject]@{ Status = "Valid"; SignerCertificate = [pscustomobject]@{ Subject = "CN=Other Publisher" } } }
                $expected = "valid Microsoft hardware publisher signature"
            }
            "kernel-policy-failure" {
                [IO.File]::WriteAllText((Join-Path $directory "deny.cmd"), "@exit /b 1`r`n", [Text.Encoding]::ASCII)
                $expected = "Kernel-policy verification failed"
            }
        }
        $failure = $null
        try {
            if ($case -eq "kernel-policy-failure") {
                & $verifier -SourceDir $directory -VerifyKernelSignature -SignTool (Join-Path $directory "deny.cmd")
            } else { & $verifier -SourceDir $directory }
        } catch { $failure = $_ }
        finally {
            if ($case -eq "missing-notices") { Move-Item (Join-Path $directory "notices-backup") (Join-Path $directory "licenses\THIRD-PARTY-NOTICES.txt") }
            if ($case -eq "tampered-sdk") { Copy-Item -LiteralPath (Join-Path $SourceDir "HIDMaestro.Core.dll") -Destination (Join-Path $directory "HIDMaestro.Core.dll") -Force }
        }
        if ($null -eq $failure -or "$failure $($failure.FullyQualifiedErrorId)" -notmatch $expected) { throw "Unexpected verifier result for ${case}: $failure" }
        Write-Host "PASS: $case rejected"
    }
}
Write-Host "PASS: original signed payload and five negative cases; no driver or trust-store changes."
