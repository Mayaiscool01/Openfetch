# OpenFetch installer for Windows (PowerShell 5.1 or 7+).
#
#   irm https://raw.githubusercontent.com/Mayaiscool01/Openfetch/main/install.ps1 | iex
#
# Downloads openfetch.exe for this machine (x64 or ARM64) from the latest
# GitHub release, checks its SHA-256, puts it in
# %LOCALAPPDATA%\Programs\openfetch and adds that folder to your user PATH.
# No administrator rights needed.
#
# Settings (set before running):
#   $env:OPENFETCH_VERSION = "v0.5.0"     # a specific release instead of the latest
#   $env:OPENFETCH_INSTALL_DIR = "D:\bin" # a different folder
#   $env:OPENFETCH_UNINSTALL = "1"        # remove it again

# Everything runs inside a function so `irm | iex` does not change settings
# in your own PowerShell session.
function Install-OpenFetch {
    $ErrorActionPreference = 'Stop'
    $ProgressPreference = 'SilentlyContinue'   # the progress bar makes downloads very slow on 5.1

    $repo = if ($env:OPENFETCH_REPO) { $env:OPENFETCH_REPO } else { 'Mayaiscool01/Openfetch' }
    $version = if ($env:OPENFETCH_VERSION) { $env:OPENFETCH_VERSION } else { 'latest' }
    $dir = if ($env:OPENFETCH_INSTALL_DIR) { $env:OPENFETCH_INSTALL_DIR } else { Join-Path $env:LOCALAPPDATA 'Programs\openfetch' }
    $base = if ($env:OPENFETCH_DOWNLOAD_BASE) { $env:OPENFETCH_DOWNLOAD_BASE } else { "https://github.com/$repo/releases/download" }

    # Windows PowerShell 5.1 defaults to old TLS versions GitHub refuses.
    [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12

    $userPath = [Environment]::GetEnvironmentVariable('Path', 'User')
    if ($null -eq $userPath) { $userPath = '' }
    $pathParts = @($userPath.Split(';') | Where-Object { $_ -ne '' })

    if ($env:OPENFETCH_UNINSTALL) {
        $exe = Join-Path $dir 'openfetch.exe'
        if (Test-Path $exe) { Remove-Item $exe -Force; Write-Host "Removed $exe" }
        if ((Test-Path $dir) -and -not (Get-ChildItem $dir -Force)) { Remove-Item $dir -Force }
        if ($pathParts -contains $dir) {
            [Environment]::SetEnvironmentVariable('Path', (($pathParts | Where-Object { $_ -ne $dir }) -join ';'), 'User')
            Write-Host "Removed $dir from your user PATH"
        }
        Write-Host 'Your config (%USERPROFILE%\.config\openfetch) was left alone.'
        return
    }

    # The OS architecture, not this process's: x64 PowerShell on ARM64 still wants ARM64.
    $arch = $null
    try { $arch = [System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture.ToString() } catch { }
    if (-not $arch) { $arch = if ($env:PROCESSOR_ARCHITEW6432) { $env:PROCESSOR_ARCHITEW6432 } else { $env:PROCESSOR_ARCHITECTURE } }
    switch -Regex ($arch) {
        '^(X64|AMD64)$' { $target = 'x86_64-pc-windows-msvc' }
        '^(Arm64|ARM64)$' { $target = 'aarch64-pc-windows-msvc' }
        default { throw "No prebuilt OpenFetch for $arch. Build from source: cargo install --locked --git https://github.com/$repo openfetch" }
    }

    if ($version -eq 'latest') {
        # Follow the /releases/latest redirect to find the tag (no API rate limit).
        $req = [Net.WebRequest]::Create("https://github.com/$repo/releases/latest")
        $req.Method = 'HEAD'
        try {
            $resp = $req.GetResponse()
            $final = $resp.ResponseUri.AbsoluteUri
            $resp.Close()
        } catch {
            throw "Could not reach GitHub to find the latest release: $($_.Exception.Message)"
        }
        if ($final -notmatch '/releases/tag/([^/]+)$') {
            throw "No published OpenFetch release found. Build from source: cargo install --locked --git https://github.com/$repo openfetch"
        }
        $version = $Matches[1]
    }

    $name = "openfetch-$version-$target"
    $tmp = Join-Path ([IO.Path]::GetTempPath()) ("openfetch-" + [Guid]::NewGuid())
    New-Item -ItemType Directory -Path $tmp | Out-Null
    try {
        $zip = Join-Path $tmp "$name.zip"
        Write-Host "Downloading OpenFetch $version for $target"
        Invoke-WebRequest -UseBasicParsing -Uri "$base/$version/$name.zip" -OutFile $zip

        # PowerShell 5.1 and 7 throw different exception types for a 404,
        # so catch everything here and do the comparison outside the try.
        $want = $null
        $sumFile = Join-Path $tmp 'sum'
        try {
            Invoke-WebRequest -UseBasicParsing -Uri "$base/$version/$name.zip.sha256" -OutFile $sumFile
            $want = ((Get-Content $sumFile -Raw).Trim() -split '\s+')[0].ToLower()
        } catch { }
        if ($want) {
            $got = (Get-FileHash $zip -Algorithm SHA256).Hash.ToLower()
            if ($want -ne $got) { throw "Checksum mismatch for $name.zip (expected $want, got $got)" }
            Write-Host 'Checksum ok'
        } else {
            Write-Warning 'No checksum file published for this release; skipping the check'
        }

        Expand-Archive -Path $zip -DestinationPath $tmp -Force
        $exe = Join-Path $tmp "$name\openfetch.exe"
        if (-not (Test-Path $exe)) { throw "Archive did not contain $name\openfetch.exe" }

        New-Item -ItemType Directory -Path $dir -Force | Out-Null
        Copy-Item $exe (Join-Path $dir 'openfetch.exe') -Force
    } finally {
        Remove-Item $tmp -Recurse -Force -ErrorAction SilentlyContinue
    }

    if ($pathParts -notcontains $dir) {
        [Environment]::SetEnvironmentVariable('Path', (($pathParts + $dir) -join ';'), 'User')
        Write-Host "Added $dir to your user PATH (open a new terminal to pick it up)"
    }
    if (($env:Path.Split(';')) -notcontains $dir) { $env:Path = "$env:Path;$dir" }

    Write-Host "Installed OpenFetch $version to $(Join-Path $dir 'openfetch.exe')"
    Write-Host "Run 'openfetch', or 'openfetch --init-config' to create %USERPROFILE%\.config\openfetch\config.toml"
    Write-Host 'Windows Terminal is recommended for the colours and block logos.'
}

Install-OpenFetch
