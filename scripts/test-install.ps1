# Tests scripts/install.ps1 against archives as a release has them, served locally, in the PowerShell that runs this.
# Usage: scripts/test-install.ps1 <directory with feedme-<target>-windows.zip, install.ps1 and SHA256SUMS>
param([Parameter(Mandatory)][string]$Dist)
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$powershell = (Get-Process -Id $PID).Path
$work = Join-Path ([IO.Path]::GetTempPath()) "feedme-test-install.$PID"
$site = Join-Path $work 'site'
function Fail($message) { throw "FAILED: $message" }

foreach ($path in 'latest\download', 'download\v1.2.3', 'download\v5.5.5', 'download\v6.6.6') {
    New-Item -ItemType Directory -Force (Join-Path $site $path) | Out-Null
    Copy-Item "$Dist\feedme-*-windows.zip", "$Dist\SHA256SUMS" (Join-Path $site $path)
}
Copy-Item "$Dist\install.ps1" "$site\latest\download"
# One that arrives whole and does not run, and one that was tampered with.
Set-Content "$work\feedme.exe" 'not a program'
$sums = foreach ($zip in Get-ChildItem "$site\download\v5.5.5\*.zip") {
    Compress-Archive -Force "$work\feedme.exe" $zip.FullName
    "$((Get-FileHash $zip.FullName).Hash.ToLower())  $($zip.Name)"
}
Set-Content "$site\download\v5.5.5\SHA256SUMS" $sums
Get-ChildItem "$site\download\v6.6.6\*.zip" | ForEach-Object { Add-Content $_.FullName 'tampered' }

$port = 18970
$server = Start-Process python -PassThru -WindowStyle Hidden -ArgumentList `
    '-m', 'http.server', $port, '--bind', '127.0.0.1', '--directory', "`"$site`""
$env:FEEDME_RELEASES_URL = "http://127.0.0.1:$port"
$env:LOCALAPPDATA = Join-Path $work 'home'
$installed = "$env:LOCALAPPDATA\Programs\feedme\feedme.exe"

# As people run it. What it says, errors too, and whether it worked.
function Install($version, $directory) {
    $env:FEEDME_VERSION = $version
    $env:FEEDME_INSTALL_DIR = $directory
    $ErrorActionPreference = 'Continue'
    $said = & $powershell -NoProfile -Command "irm $env:FEEDME_RELEASES_URL/latest/download/install.ps1 | iex" 2>&1
    $worked = $LASTEXITCODE -eq 0
    # Without the line breaks that PowerShell puts into errors to fit the window.
    [pscustomobject]@{ Worked = $worked; Said = ($said | Out-String) -replace '\r?\n(\s+\|)?\s*', ' ' }
}
function Refuses($version, $directory, $reason) {
    $result = Install $version $directory
    if ($result.Worked) { Fail "installed $version" }
    if ($result.Said -notmatch $reason) { Fail "'$reason' is not in: $($result.Said)" }
}

try {
    foreach ($attempt in 1..50) {
        try { Invoke-WebRequest -UseBasicParsing $env:FEEDME_RELEASES_URL | Out-Null; break }
        catch { Start-Sleep -Milliseconds 200 }
    }
    $result = Install
    if (-not $result.Worked -or $result.Said -notmatch 'Installed feedme .*Add .* to your PATH') { Fail $result.Said }
    & $installed --version
    if ($LASTEXITCODE -ne 0) { Fail 'it does not run' }

    # Over one that is running.
    $running = Start-Process $installed -PassThru -WindowStyle Hidden -ArgumentList `
        'serve', '--listen', '127.0.0.1:0', '--db', "`"$work\feedme.db`""
    $env:Path += ";$(Split-Path $installed)"
    $result = Install '1.2.3'
    if (-not $result.Worked -or $result.Said -match 'to your PATH') { Fail $result.Said }
    if ($running.HasExited) { Fail 'the one that was running ended' }
    Stop-Process $running
    $running.WaitForExit()

    $result = Install 'v1.2.3' "$work\other place"
    if (-not $result.Worked -or -not (Test-Path "$work\other place\feedme.exe")) { Fail $result.Said }
    Refuses 'v6.6.6' "$work\tampered" 'checksum of .* does not match'
    if (Get-ChildItem -Force "$work\tampered") { Fail 'left files behind' }
    Refuses '4.0.4' $null 'cannot download'
    Refuses '5.5.5' $null 'does not run on this machine'
    & $installed --version
    if ($LASTEXITCODE -ne 0) { Fail 'the one that was installed is gone' }
    # The one that was running is removed the next time.
    if (-not (Install).Worked) { Fail 'cannot install again' }
    $left = (Get-ChildItem -Force (Split-Path $installed)).Name
    if ("$left" -ne 'feedme.exe') { Fail "left files behind: $left" }
    "ok: install.ps1 in PowerShell $($PSVersionTable.PSVersion)"
}
finally {
    Stop-Process $server
    Remove-Item -Recurse -Force $work -ErrorAction SilentlyContinue
}
