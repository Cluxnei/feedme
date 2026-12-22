# Installs feedme's latest release for this user, without administrator rights:
#
#   irm https://github.com/Cluxnei/feedme/releases/latest/download/install.ps1 | iex
#
# $env:FEEDME_VERSION = '1.2.3' chooses a version; $env:FEEDME_INSTALL_DIR a directory other than
# %LOCALAPPDATA%\Programs\feedme. For Windows PowerShell 5.1 and later.

# Everything is in one block, so that half a download does nothing and nothing stays in the session.
& {
    $ErrorActionPreference = 'Stop'
    $ProgressPreference = 'SilentlyContinue' # Drawing it makes downloads many times slower in 5.1.

    # A PowerShell for x64 on an ARM machine says AMD64, but the processor's name is the machine's.
    $machine = "$env:PROCESSOR_ARCHITECTURE $env:PROCESSOR_ARCHITEW6432 $env:PROCESSOR_IDENTIFIER"
    if ($machine -match 'ARM') { $target = 'aarch64-windows' }
    elseif ($machine -match 'AMD64') { $target = 'x86_64-windows' }
    else { throw "feedme install: there is no build for $env:PROCESSOR_ARCHITECTURE" }
    $archive = "feedme-$target.zip"

    $releases = $env:FEEDME_RELEASES_URL
    if (-not $releases) { $releases = 'https://github.com/Cluxnei/feedme/releases' }
    if ($env:FEEDME_VERSION) { $url = "$releases/download/v$($env:FEEDME_VERSION -replace '^v')" }
    else { $url = "$releases/latest/download" }
    $directory = $env:FEEDME_INSTALL_DIR
    if (-not $directory) { $directory = Join-Path $env:LOCALAPPDATA 'Programs\feedme' }

    # 5.1 may not offer it by itself.
    [Net.ServicePointManager]::SecurityProtocol =
        [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12

    # Beside its destination, so that the last step is a rename: never half a binary.
    $work = Join-Path $directory ".feedme-install.$([IO.Path]::GetRandomFileName())"
    try { New-Item -ItemType Directory -Force $work | Out-Null }
    catch { throw "feedme install: cannot write to $directory; choose another with FEEDME_INSTALL_DIR" }
    try {
        Write-Host "Downloading feedme for $target"
        foreach ($file in $archive, 'SHA256SUMS') {
            try { Invoke-WebRequest -UseBasicParsing "$url/$file" -OutFile (Join-Path $work $file) }
            catch { throw "feedme install: cannot download $url/${file}: $($_.Exception.Message)" }
        }
        $expected = Get-Content (Join-Path $work 'SHA256SUMS') | ForEach-Object {
            $sum, $name = $_ -split '\s+\*?', 2
            if ($name -eq $archive) { $sum }
        }
        if (-not $expected) { throw "feedme install: SHA256SUMS does not list $archive" }
        $actual = (Get-FileHash -Algorithm SHA256 (Join-Path $work $archive)).Hash
        if ($actual -ne $expected) { throw "feedme install: the checksum of $archive does not match" }

        Expand-Archive (Join-Path $work $archive) (Join-Path $work 'new')
        $new = Join-Path $work 'new\feedme.exe'
        $version = $null
        try { $version = & $new --version } catch { Write-Host $_.Exception.Message }
        if (-not $version -or $LASTEXITCODE -ne 0) {
            throw ("feedme install: feedme for $target does not run on this machine, so nothing was installed or " +
                'replaced. Smart App Control or an antivirus may have blocked it, since it is not signed. ' +
                'If not, please report it: https://github.com/Cluxnei/feedme/issues')
        }

        # A program that is running cannot be overwritten, but it can be renamed.
        $installed = Join-Path $directory 'feedme.exe'
        Remove-Item (Join-Path $directory 'feedme.*.old') -ErrorAction SilentlyContinue
        $old = $null
        if (Test-Path $installed) {
            $old = Join-Path $directory "feedme.$([IO.Path]::GetRandomFileName()).old"
            Move-Item $installed $old
        }
        try { Move-Item $new $installed }
        catch {
            if ($old) { Move-Item $old $installed }
            throw
        }
        if ($old) { Remove-Item $old -ErrorAction SilentlyContinue }
        Write-Host "Installed $version in $installed"
        if (($env:Path -split ';').TrimEnd('\') -notcontains $directory.TrimEnd('\')) {
            Write-Host "Add $directory to your PATH to run it as feedme. In this window:"
            Write-Host "  `$env:Path += ';$directory'"
            Write-Host "For good: Start menu, 'Edit environment variables for your account', Path."
        }
    }
    finally { Remove-Item -Recurse -Force $work -ErrorAction SilentlyContinue }
}
