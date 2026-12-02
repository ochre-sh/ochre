$ErrorActionPreference = "Stop"

$Repo = if ($env:OCHRE_REPO) { $env:OCHRE_REPO } else { "ochre-sh/ochre" }
$InstallDir = if ($env:OCHRE_INSTALL_DIR) { $env:OCHRE_INSTALL_DIR } else { Join-Path $env:USERPROFILE ".ochre\bin" }
$Target = "x86_64-pc-windows-msvc"
$Asset = "ochre-$Target.zip"
$Url = "https://github.com/$Repo/releases/latest/download/$Asset"

Write-Host "Installing Ochre for $Target..." -ForegroundColor Yellow

$TmpDir = Join-Path ([System.IO.Path]::GetTempPath()) ("ochre-install-" + [System.Guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Path $TmpDir | Out-Null

try {
    $ZipPath = Join-Path $TmpDir $Asset
    Invoke-WebRequest -Uri $Url -OutFile $ZipPath -UseBasicParsing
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
