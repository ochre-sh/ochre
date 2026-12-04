$ErrorActionPreference = "Stop"

$Repo = if ($env:OCHRE_REPO) { $env:OCHRE_REPO } else { "ochre-sh/ochre" }
$InstallDir = if ($env:OCHRE_INSTALL_DIR) { $env:OCHRE_INSTALL_DIR } else { Join-Path $env:USERPROFILE ".ochre\bin" }
$Version = if ($env:OCHRE_VERSION) { $env:OCHRE_VERSION } else { "latest" }
$Target = "x86_64-pc-windows-msvc"
$Asset = "ochre-$Target.zip"

if ($env:OCHRE_RELEASE_BASE_URL) {
    $BaseUrl = $env:OCHRE_RELEASE_BASE_URL.TrimEnd("/")
} elseif ($Version -eq "latest") {
    $BaseUrl = "https://github.com/$Repo/releases/latest/download"
} else {
    $Tag = if ($Version.StartsWith("v")) { $Version } else { "v$Version" }
    $BaseUrl = "https://github.com/$Repo/releases/download/$Tag"
}

$Url = "$BaseUrl/$Asset"
$SumsUrl = "$BaseUrl/SHA256SUMS.txt"

Write-Host "Installing Ochre ($Version) for $Target..." -ForegroundColor Yellow

$TmpDir = Join-Path ([System.IO.Path]::GetTempPath()) ("ochre-install-" + [System.Guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Path $TmpDir | Out-Null

try {
    $ZipPath = Join-Path $TmpDir $Asset
    $SumsPath = Join-Path $TmpDir "SHA256SUMS.txt"

    Invoke-WebRequest -Uri $Url -OutFile $ZipPath -UseBasicParsing
    try {
        Invoke-WebRequest -Uri $SumsUrl -OutFile $SumsPath -UseBasicParsing
    } catch {
        throw "Could not download checksum manifest $SumsUrl (refusing unverified install)."
    }

    $ExpectedHash = $null
    foreach ($line in Get-Content -Path $SumsPath) {
        $trimmed = $line.Trim()
        if (-not $trimmed) { continue }
        $parts = $trimmed -split "\s+", 2
        if ($parts.Length -eq 2) {
            $fileName = $parts[1].TrimStart("*")
            if ($fileName -eq $Asset) {
                $ExpectedHash = $parts[0].ToLowerInvariant()
                break
            }
        }
    }

    if (-not $ExpectedHash) {
        throw "No SHA-256 entry found for $Asset in SHA256SUMS.txt (refusing unverified install)."
    }

    $ActualHash = (Get-FileHash -Path $ZipPath -Algorithm SHA256).Hash.ToLowerInvariant()
    if ($ActualHash -ne $ExpectedHash) {
        throw "SHA-256 checksum mismatch for $Asset! Expected: $ExpectedHash, Actual: $ActualHash"
    }

    Write-Host "✓ Verified SHA-256 checksum for $Asset" -ForegroundColor Green

    Expand-Archive -Path $ZipPath -DestinationPath $TmpDir -Force

    New-Item -ItemType Directory -Path $InstallDir -Force | Out-Null
    Copy-Item -Path (Join-Path $TmpDir "ochre.exe") -Destination (Join-Path $InstallDir "ochre.exe") -Force

    $UserPath = [Environment]::GetEnvironmentVariable("Path", "User")
    if ($UserPath -notlike "*$InstallDir*") {
        $NewPath = if ($UserPath) { "$UserPath;$InstallDir" } else { $InstallDir }
        [Environment]::SetEnvironmentVariable("Path", $NewPath, "User")
        Write-Host "Added $InstallDir to your User PATH (restart your terminal to use 'ochre')." -ForegroundColor Cyan
    }

    Write-Host "✓ Installed ochre.exe to $InstallDir\ochre.exe" -ForegroundColor Green
    Write-Host "Run 'ochre --version' or 'ochre repl' to get started!"
} finally {
    Remove-Item -Path $TmpDir -Recurse -Force -ErrorAction SilentlyContinue
}
