# Unit matrix for the installer's application-directory protection check (2026-12-04).
# Verifies Assert-DirectoryProtected accepts admin-only ACLs and rejects any write-family
# grant for non-administrative principals.
$ErrorActionPreference = "Stop"
Set-StrictMode -Version Latest
[Console]::OutputEncoding = [Text.Encoding]::UTF8

$installer = Join-Path $PSScriptRoot "install-service.ps1"
$tokens = $null
$errors = $null
$ast = [Management.Automation.Language.Parser]::ParseFile($installer, [ref]$tokens, [ref]$errors)
if ($errors.Count) { throw $errors[0] }
$definitions = $ast.FindAll({ param($node) $node -is [Management.Automation.Language.FunctionDefinitionAst] }, $false)

$root = Join-Path $env:TEMP ("sayall-acl-tests-" + [Guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Path $root | Out-Null
$me = [Security.Principal.WindowsIdentity]::GetCurrent().User
$results = @()

# Always build a FRESH DirectorySecurity: a Get-Acl round-trip carries the SACL
# PRESENT flag and Set-Acl would then demand SeSecurityPrivilege.
function Set-ProtectedBase([string]$Path, [object[]]$ExtraRules = @()) {
    $acl = New-Object Security.AccessControl.DirectorySecurity
    $acl.SetAccessRuleProtection($true, $false)
    foreach ($sid in @("S-1-5-18", "S-1-5-32-544")) {
        $acl.AddAccessRule([Security.AccessControl.FileSystemAccessRule]::new(
            [Security.Principal.SecurityIdentifier]::new($sid), "FullControl", "ContainerInherit,ObjectInherit", "None", "Allow"))
    }
    $acl.AddAccessRule([Security.AccessControl.FileSystemAccessRule]::new(
        $me, "ReadAndExecute", "ContainerInherit,ObjectInherit", "None", "Allow"))
    foreach ($rule in $ExtraRules) { $acl.AddAccessRule($rule) }
    Set-Acl -LiteralPath $Path -AclObject $acl
}
function New-Rule([string]$sid, [string]$rights) {
    [Security.AccessControl.FileSystemAccessRule]::new(
        [Security.Principal.SecurityIdentifier]::new($sid), $rights, "ContainerInherit,ObjectInherit", "None", "Allow")
}

$cases = @(
    @{ Name = "protected-baseline"; ExpectPass = $true;  Arrange = { param($dir) Set-ProtectedBase $dir } },
    @{ Name = "users-modify";       ExpectPass = $false; Arrange = { param($dir) Set-ProtectedBase $dir @((New-Rule "S-1-5-32-545" "Modify")) } },
    @{ Name = "everyone-full";      ExpectPass = $false; Arrange = { param($dir) Set-ProtectedBase $dir @((New-Rule "S-1-1-0" "FullControl")) } },
    @{ Name = "current-user-write"; ExpectPass = $false; Arrange = { param($dir)
            $rule = [Security.AccessControl.FileSystemAccessRule]::new(
                $me, "Write", "ContainerInherit,ObjectInherit", "None", "Allow")
            Set-ProtectedBase $dir @($rule)
        } },
    # 2026-12-26 customer: a Program Files service folder carried ALL APPLICATION
    # PACKAGES with mask 0x20019 (ReadData|ReadExtendedAttributes|
    # WriteExtendedAttributes|ReadPermissions). Metadata-only bits cannot replace
    # binaries and must not fail the guard (positive control: this failed before
    # the 2026-12-28 write-mask fix).
    @{ Name = "all-app-packages-meta-read"; ExpectPass = $true; Arrange = { param($dir)
            $rule = [Security.AccessControl.FileSystemAccessRule]::new(
                [Security.Principal.SecurityIdentifier]::new("S-1-15-2-1"),
                [Security.AccessControl.FileSystemRights]0x20019, "ContainerInherit,ObjectInherit", "None", "Allow")
            Set-ProtectedBase $dir @($rule)
        } },
    @{ Name = "all-app-packages-write"; ExpectPass = $false; Arrange = { param($dir) Set-ProtectedBase $dir @((New-Rule "S-1-15-2-1" "Write")) } }
)

foreach ($case in $cases) {
    try {
        & {
            foreach ($definition in $definitions) { . ([scriptblock]::Create($definition.Extent.Text)) }
            $dir = Join-Path $root $case.Name
            New-Item -ItemType Directory -Path $dir | Out-Null
            & $case.Arrange $dir
            $threw = $false
            try { Assert-DirectoryProtected $dir } catch { $threw = $true }
            if ($threw -eq $case.ExpectPass) {
                throw ("expected {0}, got {1}" -f $(if ($case.ExpectPass) { "accept" } else { "rejection" }), $(if ($threw) { "rejection" } else { "acceptance" }))
            }
        }
        $results += [pscustomobject]@{ Case = $case.Name; Result = "PASS" }
    } catch {
        $results += [pscustomobject]@{ Case = $case.Name; Result = "FAIL"; Error = $_.Exception.Message }
    }
}

$results | Format-Table -AutoSize | Out-Host
$failed = @($results | Where-Object { $_.Result -ne "PASS" })
# Restore a deletable ACL (fresh object, no SACL) before removing the protected fixtures.
Get-ChildItem -LiteralPath $root -Directory -ErrorAction SilentlyContinue | ForEach-Object {
    try {
        $fix = New-Object Security.AccessControl.DirectorySecurity
        $fix.SetAccessRuleProtection($false, $false)
        $fix.AddAccessRule([Security.AccessControl.FileSystemAccessRule]::new(
            $me, "FullControl", "ContainerInherit,ObjectInherit", "None", "Allow"))
        Set-Acl -LiteralPath $_.FullName -AclObject $fix
    } catch { }
}
Remove-Item -LiteralPath $root -Recurse -Force -ErrorAction SilentlyContinue
if ($failed.Count) { throw ("installer directory-ACL matrix failed: " + (($failed | ForEach-Object { $_.Case }) -join ", ")) }
Write-Output ("installer directory-ACL matrix passed: " + $results.Count + " cases")
