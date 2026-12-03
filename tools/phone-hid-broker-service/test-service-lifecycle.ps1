param(
    [Parameter(Mandatory = $true)][string]$ServiceSource,
    [Parameter(Mandatory = $true)][string]$FixtureSource,
    [switch]$Scm
)
$ErrorActionPreference = "Stop"
Set-StrictMode -Version Latest
$id = [Guid]::NewGuid().ToString("N")
$base = $env:TEMP
if ($Scm) {
    $principal = [Security.Principal.WindowsPrincipal]::new([Security.Principal.WindowsIdentity]::GetCurrent())
    if (-not $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) { throw "SCM tests require elevation" }
    $base = $env:ProgramFiles
}
$directory = Join-Path $base "SayAllServiceFixture-$id"
New-Item -ItemType Directory -Path $directory | Out-Null
foreach ($source in @($ServiceSource, $FixtureSource)) {
    foreach ($item in Get-ChildItem -LiteralPath $source -Force) { Copy-Item -LiteralPath $item.FullName -Destination $directory -Recurse -Force }
}
Copy-Item -LiteralPath (Join-Path $FixtureSource "ProtocolTests.exe") -Destination (Join-Path $directory "PhoneHidBroker.exe") -Force
$marker = Join-Path $directory "argument with spaces.txt"
$executable = Join-Path $directory "phone-hid-broker-service.exe"
if (-not $Scm) {
    $process = Start-Process -FilePath $executable -ArgumentList ('--service-fixture "' + $marker + '" once') -PassThru
    if (-not $process.WaitForExit(10000)) { throw "Interactive service fixture did not exit" }
    if (-not (Test-Path -LiteralPath $marker) -or [IO.File]::ReadAllText($marker) -notmatch "^ready pid=\d+$") { throw "Service host did not preserve argument boundaries" }
    Write-Host "PASS: argument with spaces survived the service host; no SCM or HID changes."
    return
}
$name = "SayAllServiceFixture" + $id.Substring(0, 12)
$command = '"' + $executable + '" --service-fixture "' + $marker + '" hold'
$registered = $false
$childId = 0
function Start-Fixture {
    Start-Service -Name $name
    $deadline = [DateTime]::UtcNow.AddSeconds(10)
    do {
        if (Test-Path -LiteralPath $marker) {
            $match = [regex]::Match([IO.File]::ReadAllText($marker), '^ready pid=(\d+)')
            if ($match.Success -and [int]$match.Groups[1].Value -ne $script:childId) {
                $script:childId = [int]$match.Groups[1].Value
                return
            }
        }
        Start-Sleep -Milliseconds 100
    } while ([DateTime]::UtcNow -lt $deadline)
    throw "Fixture child did not start"
}
function Stop-Fixture {
    $controller = Get-Service -Name $name
    try {
        if ($controller.Status -ne "Stopped") {
            if ($controller.Status -ne "StopPending") { $controller.Stop() }
            $controller.WaitForStatus([ServiceProcess.ServiceControllerStatus]::Stopped, [TimeSpan]::FromSeconds(15))
        }
    } finally { $controller.Dispose() }
    if (Get-Process -Id $script:childId -ErrorAction SilentlyContinue) { throw "Fixture child survived service stop" }
}
try {
    New-Service -Name $name -BinaryPathName $command -StartupType Manual | Out-Null
    $registered = $true
    foreach ($cycle in 1..3) {
        Start-Fixture
        $watch = [Diagnostics.Stopwatch]::StartNew()
        Stop-Fixture
        Write-Host "PASS: SCM start-stop cycle=$cycle elapsed_ms=$($watch.ElapsedMilliseconds) child_exited=true"
    }
    Start-Fixture
    [IO.File]::WriteAllText($marker + ".exit", "exit")
    $controller = Get-Service -Name $name
    try { $controller.WaitForStatus([ServiceProcess.ServiceControllerStatus]::Stopped, [TimeSpan]::FromSeconds(15)) }
    finally { $controller.Dispose() }
    if (Get-Process -Id $script:childId -ErrorAction SilentlyContinue) { throw "Fixture child did not exit" }
    Write-Host "PASS: unexpected child exit stopped the service."
} finally {
    if ($registered) {
        Stop-Fixture
        & sc.exe delete $name | Out-Host
        if ($LASTEXITCODE -ne 0) { throw "Fixture service cleanup failed: $name" }
    }
}
Write-Host "PASS: isolated SCM lifecycle; no HID adapter or existing SayAll service touched."
