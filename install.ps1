$ErrorActionPreference = "Stop"

$Repo = if ($env:MOLIPANDA_REPO) { $env:MOLIPANDA_REPO } else { "gogibeta/molipanda" }
$Version = if ($env:MOLIPANDA_VERSION) { $env:MOLIPANDA_VERSION } else { "latest" }
$InstallDir = if ($env:MOLIPANDA_INSTALL_DIR) { $env:MOLIPANDA_INSTALL_DIR } else { "$HOME\.local\bin" }
$Asset = "molipanda-windows-x86_64.zip"

New-Item -ItemType Directory -Force -Path $InstallDir | Out-Null
$TmpDir = Join-Path $env:TEMP ("molipanda-" + [Guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Force -Path $TmpDir | Out-Null

try {
    Write-Host "==> Downloading $Asset from $Repo ($Version)..."
    if (Get-Command gh -ErrorAction SilentlyContinue) {
        if ($Version -eq "latest") {
            gh release download --repo $Repo --pattern $Asset --dir $TmpDir
        } else {
            gh release download $Version --repo $Repo --pattern $Asset --dir $TmpDir
        }
    } else {
        $Url = if ($Version -eq "latest") {
            "https://github.com/$Repo/releases/latest/download/$Asset"
        } else {
            "https://github.com/$Repo/releases/download/$Version/$Asset"
        }
        Invoke-WebRequest -Uri $Url -OutFile (Join-Path $TmpDir $Asset)
    }
    Expand-Archive -Path (Join-Path $TmpDir $Asset) -DestinationPath $TmpDir -Force
    Copy-Item -Path (Join-Path $TmpDir "molipanda.exe") -Destination (Join-Path $InstallDir "molipanda.exe") -Force
    Write-Host "==> Installed molipanda.exe to $InstallDir\molipanda.exe"
    Write-Host "Add $InstallDir to your PATH and run: molipanda doctor"
    $MoliExe = Join-Path $InstallDir "moli.exe"
    if (-not (Get-Command moli -ErrorAction SilentlyContinue) -and -not (Test-Path $MoliExe)) {
        Write-Host "==> Installing the Moli engine..."
        $MoliAsset = "moli-x86_64-pc-windows-msvc.zip"
        $MoliZip = Join-Path $TmpDir $MoliAsset
        try {
            Invoke-WebRequest -Uri "https://github.com/lexmount/moli/releases/latest/download/$MoliAsset" -OutFile $MoliZip
            $MoliDir = Join-Path $TmpDir "moli"
            Expand-Archive -Path $MoliZip -DestinationPath $MoliDir -Force
            $Found = Get-ChildItem -Path $MoliDir -Recurse -Filter "moli.exe" | Select-Object -First 1
            if ($Found) { Copy-Item $Found.FullName $MoliExe -Force; Write-Host "==> Installed moli.exe" }
        } catch { Write-Host "note: install Moli manually from https://github.com/lexmount/moli/releases" }
    }
    $Exe = Join-Path $InstallDir "molipanda.exe"
    if (Test-Path $Exe) {
        Write-Host "==> Setting up the pure-Rust challenge solver (bash + cargo + cmake + nasm required)"
        $env:PATH = "$InstallDir;$env:PATH"
        & $Exe setup --install-cfsolve
        if ($LASTEXITCODE -ne 0) { Write-Host "note: run '$Exe setup --install-cfsolve' after installing the build tools" }
    }
} finally {
    Remove-Item -Recurse -Force $TmpDir -ErrorAction SilentlyContinue
}
