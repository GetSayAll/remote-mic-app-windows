# Regression for the holder's bounded relay (2026-12-04):
#   idle lease expiry -> late command byte -> link recycle -> executor re-attach -> clean session.
#
# Scenario: a fake executor acks 'D', then stops acking (lease expired) while the app sends a
# late 'K'. The holder's bounded echo wait must abort the session and recycle the upstream
# link (upstream-lost) so the late echo cannot poison the next session; a freshly re-attached
# executor then serves a full D/K/U session cleanly.
param(
    [string]$DotnetExe = $(if (Get-Command dotnet -ErrorAction SilentlyContinue) { "dotnet" } else { throw "dotnet not found; pass -DotnetExe" }),
    [int]$HopTimeoutSeconds = 10,
    [int]$OverallTimeoutSeconds = 120
)
$ErrorActionPreference = "Stop"
Set-StrictMode -Version Latest
[Console]::OutputEncoding = [Text.Encoding]::UTF8

$root = Join-Path $env:TEMP ("sayall-holder-it-" + [Guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Path $root | Out-Null
$holderLog = Join-Path $root "holder.log"
$holderErr = Join-Path $root "holder.err.log"
$tokenPath = Join-Path $root "relay.token"
$tokenBytes = New-Object byte[] 32
$rng = [Security.Cryptography.RNGCryptoServiceProvider]::new()
try { $rng.GetBytes($tokenBytes) } finally { $rng.Dispose() }
[IO.File]::WriteAllText($tokenPath, (($tokenBytes | ForEach-Object { $_.ToString("x2") }) -join ""), [Text.Encoding]::ASCII)

$holderDll = Join-Path $PSScriptRoot "bin\Release\net10.0-windows10.0.26100.0\win-x64\phone-hid-relay-holder.dll"
if (-not (Test-Path -LiteralPath $holderDll)) { throw "Build first: dotnet build tools/phone-hid-relay-holder -c Release" }

$self = Get-Process -Id $PID
$appHash = (Get-FileHash -LiteralPath $self.MainModule.FileName -Algorithm SHA256).Hash.ToLowerInvariant()
$deadline = [DateTime]::UtcNow.AddSeconds($OverallTimeoutSeconds)

function Wait-HolderCount([string]$pattern, [int]$minimum, [int]$timeoutSeconds = 20) {
    $limit = [DateTime]::UtcNow.AddSeconds($timeoutSeconds)
    while ([DateTime]::UtcNow -lt $limit) {
        if (Test-Path -LiteralPath $holderLog) {
            $text = Get-Content -LiteralPath $holderLog -Raw -ErrorAction SilentlyContinue
            if ($text -and ([regex]::Matches($text, $pattern)).Count -ge $minimum) { return }
        }
        Start-Sleep -Milliseconds 150
    }
    throw "holder log never reached $minimum x $pattern`n--- holder.log ---`n$(Get-Content -LiteralPath $holderLog -Raw -ErrorAction SilentlyContinue)"
}

function Wait-HolderLog([string]$pattern, [int]$timeoutSeconds = 20) {
    $limit = [DateTime]::UtcNow.AddSeconds($timeoutSeconds)
    while ([DateTime]::UtcNow -lt $limit) {
        if ((Test-Path -LiteralPath $holderLog) -and
            ((Get-Content -LiteralPath $holderLog -Raw -ErrorAction SilentlyContinue) -match $pattern)) {
            return
        }
        Start-Sleep -Milliseconds 150
    }
    throw "holder log never matched: $pattern`n--- holder.log ---`n$(Get-Content -LiteralPath $holderLog -Raw -ErrorAction SilentlyContinue)"
}

function New-Pipe([string]$name) {
    $stream = [IO.Pipes.NamedPipeClientStream]::new(".", $name, [IO.Pipes.PipeDirection]::InOut)
    try { $stream.Connect(5000) } catch { $stream.Dispose(); throw "pipe connect failed: $name" }
    return $stream
}

function Read-Bytes([IO.Pipes.NamedPipeClientStream]$stream, [int]$count, [string]$label) {
    $bytes = New-Object byte[] $count
    $read = 0
    while ($read -lt $count) {
        $task = $stream.ReadAsync($bytes, $read, $count - $read)
        if (-not $task.Wait(15000)) { throw "${label}: read timed out" }
        $n = $task.Result
        if ($n -le 0) { throw "${label}: unexpected EOF after $read/$count bytes" }
        $read += $n
    }
    return , $bytes
}

$holder = $null
$holderNegative = $null
$link1 = $null
$link2 = $null
$app1 = $null
$app2 = $null
try {
    # 0) Directory protection: an app executable living in a user-writable directory must
    # be rejected without the internal-test override. The peering "app" here is a COPY of
    # powershell.exe placed in TEMP (this script's own powershell lives in System32 and is
    # therefore protected, which the main scenario below exercises by default).
    $fakeAppDir = Join-Path $root "fake-app"
    New-Item -ItemType Directory -Path $fakeAppDir | Out-Null
    $fakeApp = Join-Path $fakeAppDir "powershell.exe"
    Copy-Item -LiteralPath (Join-Path $PSHOME "powershell.exe") -Destination $fakeApp -Force
    $fakeAppHash = (Get-FileHash -LiteralPath $fakeApp -Algorithm SHA256).Hash.ToLowerInvariant()
    $negativeLog = Join-Path $root "holder-negative.log"
    $negativeToken = Join-Path $root "relay-negative.token"
    Copy-Item -LiteralPath $tokenPath -Destination $negativeToken
    $holderNegative = Start-Process -FilePath $DotnetExe -ArgumentList @($holderDll, $fakeAppHash, "--token-file", $negativeToken) `
        -RedirectStandardOutput $negativeLog -RedirectStandardError (Join-Path $root "holder-negative.err.log") -PassThru -WindowStyle Hidden
    $negDeadline = [DateTime]::UtcNow.AddSeconds(20)
    while ([DateTime]::UtcNow -lt $negDeadline) {
        if ((Test-Path -LiteralPath $negativeLog) -and
            ((Get-Content -LiteralPath $negativeLog -Raw -ErrorAction SilentlyContinue) -match "holder=ready pid=(\d+)")) { break }
        Start-Sleep -Milliseconds 150
    }
    $negPid = [int](Select-String -LiteralPath $negativeLog -Pattern "holder=ready pid=(\d+)").Matches[0].Groups[1].Value
    $negConnect = "[IO.Pipes.NamedPipeClientStream]::new('.', 'SayAll.PhoneDoubao.v1." + $negPid + "', [IO.Pipes.PipeDirection]::InOut).Connect(3000)"
    $negChild = Start-Process -FilePath $fakeApp -ArgumentList @('-NoProfile', '-Command', $negConnect) -PassThru -WindowStyle Hidden
    $negLimit = [DateTime]::UtcNow.AddSeconds(8)
    $rejected = $false
    while ([DateTime]::UtcNow -lt $negLimit) {
        if ((Get-Content -LiteralPath $negativeLog -Raw -ErrorAction SilentlyContinue) -match "session=peer-rejected reason=app-dir-unprotected") {
            $rejected = $true; break
        }
        Start-Sleep -Milliseconds 150
    }
    if (-not $negChild.HasExited) { try { Stop-Process -Id $negChild.Id -Force } catch { } }
    if (-not $rejected) { throw "holder did not reject an app in a user-writable directory" }
    try { Stop-Process -Id $holderNegative.Id -Force } catch { }
    $holderNegative = $null
    Write-Output "holder rejected unprotected app directory as expected"

    $holder = Start-Process -FilePath $DotnetExe -ArgumentList @($holderDll, $appHash, "--token-file", $tokenPath) `
        -RedirectStandardOutput $holderLog -RedirectStandardError $holderErr -PassThru -WindowStyle Hidden
    Wait-HolderLog "holder=ready pid=(\d+)" 20 | Out-Null
    $readyLine = (Select-String -LiteralPath $holderLog -Pattern "holder=ready pid=(\d+)").Matches[0].Groups[1].Value
    $holderPid = [int]$readyLine
    $appName = "SayAll.PhoneDoubao.v1.$holderPid"
    $relayName = "SayAll.PhoneDoubaoRelay.v1.$holderPid"

    # 1) executor #1 attaches and completes the token hello.
    $execLog = Join-Path $root "executor.log"
    $link1 = New-Pipe $relayName
    $hello = New-Object byte[] (33)
    $hello[0] = [byte][char]'H'
    [Array]::Copy($tokenBytes, 0, $hello, 1, 32)
    $link1.Write($hello, 0, $hello.Length)
    $link1.Flush()
    Wait-HolderLog "holder=upstream-connected" 10 | Out-Null

    # 2) session: app sends D, executor acks it.
    $app1 = New-Pipe $appName
    if ((Read-Bytes $link1 1 "frame-start")[0] -ne [byte][char]'S') { throw "executor1: expected session start frame" }
    $app1.WriteByte([byte][char]'D'); $app1.Flush()
    $cmd = (Read-Bytes $link1 1 "command D")[0]
    if ($cmd -ne [byte][char]'D') { throw "executor1: expected D, got $([char]$cmd)" }
    $link1.WriteByte([byte][char]'D'); $link1.Flush()
    if ((Read-Bytes $app1 1 "ack D")[0] -ne [byte][char]'D') { throw "app: D was not acknowledged" }

    # 3) simulate lease expiry: executor #1 stops acking; the app sends a LATE command.
    $app1.WriteByte([byte][char]'K'); $app1.Flush()

    # 4) the holder's bounded echo wait must abort the session and recycle the link.
    Wait-HolderLog "session=aborted" ($HopTimeoutSeconds + 8) | Out-Null
    Wait-HolderLog "holder=upstream-lost" 8 | Out-Null
    try { $null = $link1.ReadByte() } catch { }
    $link1.Dispose(); $link1 = $null

    # 5) a fresh executor re-attaches (link recycle = late bytes discarded).
    $link2 = New-Pipe $relayName
    $link2.Write($hello, 0, $hello.Length)
    $link2.Flush()
    Wait-HolderCount "holder=upstream-connected" 2 10 | Out-Null

    # 6) the next session is clean end-to-end: D/K/U with echoes, then FrameEnd.
    $app2 = New-Pipe $appName
    if ((Read-Bytes $link2 1 "frame-start 2")[0] -ne [byte][char]'S') { throw "executor2: expected session start frame" }
    foreach ($step in @(@("D", "D"), @("K", "K"), @("U", "U"))) {
        $app2.WriteByte([byte][char]$step[0]); $app2.Flush()
        $got = (Read-Bytes $link2 1 "command $($step[0]) 2")[0]
        if ($got -ne [byte][char]$step[0]) { throw "executor2: expected $($step[0]), got $([char]$got)" }
        $link2.WriteByte([byte][char]$step[1]); $link2.Flush()
        if ((Read-Bytes $app2 1 "ack $($step[1]) 2")[0] -ne [byte][char]$step[1]) { throw "app2: $($step[1]) was not acknowledged" }
    }
    $app2.Dispose(); $app2 = $null
    $end = (Read-Bytes $link2 1 "frame end")[0]
    if ($end -ne [byte][char]'E') { throw "executor2: expected end frame, got $([char]$end)" }
    Wait-HolderLog "session=end" 8 | Out-Null

    Write-Output "holder bounded-echo regression passed (abort -> recycle -> reattach -> clean session)"
}
finally {
    foreach ($s in @($app1, $app2, $link1, $link2)) { if ($s) { try { $s.Dispose() } catch { } } }
    if ($holder -and -not $holder.HasExited) { try { Stop-Process -Id $holder.Id -Force } catch { } }
    if ($holderNegative -and -not $holderNegative.HasExited) { try { Stop-Process -Id $holderNegative.Id -Force } catch { } }
    Start-Sleep -Milliseconds 300
    Remove-Item -LiteralPath $root -Recurse -Force -ErrorAction SilentlyContinue
}
