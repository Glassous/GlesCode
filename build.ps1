param([switch]$Installer)
$ErrorActionPreference = 'Stop'
Set-Location $PSScriptRoot

$appVersion = '0.2.0'
$rootDir = $PSScriptRoot
$distDir = Join-Path $rootDir 'dist'
$releaseDir = Join-Path $rootDir 'release'
$payloadZip = Join-Path $rootDir 'apps\gui\payload.zip'

New-Item -ItemType Directory -Force $distDir | Out-Null

# 清理历史上遗留的 Code OSS / Node.js 运行时目录
$legacyRuntime = Join-Path $distDir 'runtime'
if (Test-Path $legacyRuntime) {
    Remove-Item $legacyRuntime -Recurse -Force
}

Write-Host 'Building GlesCode (pure Rust + GPUI)...'
cargo build --release -p glescode-gui --bin GlesCode
if ($LASTEXITCODE) { throw 'Cargo build GlesCode failed' }

Copy-Item (Join-Path $rootDir 'target\release\GlesCode.exe') (Join-Path $distDir 'GlesCode.exe') -Force
Write-Host "Built: $(Join-Path $distDir 'GlesCode.exe')"

if ($Installer) {
    try {
        Write-Host 'Building Uninstall.exe (pure Rust + GPUI)...'
        cargo build --release -p glescode-gui --bin Uninstall
        if ($LASTEXITCODE) { throw 'Cargo build Uninstall failed' }
        Copy-Item (Join-Path $rootDir 'target\release\Uninstall.exe') (Join-Path $distDir 'Uninstall.exe') -Force

        $stageDir = Join-Path $rootDir '.cache\installer-stage'
        if (Test-Path $stageDir) { Remove-Item $stageDir -Recurse -Force }
        New-Item -ItemType Directory -Force $stageDir | Out-Null
        Copy-Item (Join-Path $distDir 'GlesCode.exe') (Join-Path $stageDir 'GlesCode.exe') -Force
        Copy-Item (Join-Path $distDir 'Uninstall.exe') (Join-Path $stageDir 'Uninstall.exe') -Force
        Copy-Item (Join-Path $rootDir 'LICENSE') (Join-Path $stageDir 'LICENSE') -Force
        Copy-Item (Join-Path $rootDir 'notices') (Join-Path $stageDir 'notices') -Recurse -Force

        if (Test-Path $payloadZip) { Remove-Item $payloadZip -Force }
        Add-Type -AssemblyName System.IO.Compression.FileSystem
        [System.IO.Compression.ZipFile]::CreateFromDirectory(
            $stageDir,
            $payloadZip,
            [System.IO.Compression.CompressionLevel]::Optimal,
            $false
        )
        Remove-Item $stageDir -Recurse -Force

        Write-Host 'Building GlesCodeSetup (pure Rust + GPUI)...'
        cargo build --release -p glescode-gui --bin GlesCodeSetup --features installer-payload
        if ($LASTEXITCODE) { throw 'Cargo build GlesCodeSetup failed' }

        New-Item -ItemType Directory -Force $releaseDir | Out-Null
        $setupName = "GlesCode-$appVersion-win-x64-setup.exe"
        $setupOut = Join-Path $releaseDir $setupName
        Copy-Item (Join-Path $rootDir 'target\release\GlesCodeSetup.exe') $setupOut -Force

        $setupHash = (Get-FileHash $setupOut -Algorithm SHA256).Hash
        [System.IO.File]::WriteAllText(
            (Join-Path $releaseDir 'SHA256.txt'),
            "$setupHash  $setupName`r`n",
            (New-Object System.Text.UTF8Encoding($false))
        )
        Write-Host "Setup package generated: $setupOut"
        Write-Host "SHA256: $setupHash"
    } finally {
        Remove-Item $payloadZip -Force -ErrorAction SilentlyContinue
    }
}
