param(
    [switch]$Installer,
    [int]$CompressionLevel = 22
)
$ErrorActionPreference = 'Stop'
Set-Location $PSScriptRoot

$appVersion = '0.2.0'
$rootDir = $PSScriptRoot
$distDir = Join-Path $rootDir 'dist'
$releaseDir = Join-Path $rootDir 'release'

New-Item -ItemType Directory -Force $distDir | Out-Null

# 清理历史上遗留的 Code OSS / Node.js 运行时目录与旧版内联 payload.zip
$legacyRuntime = Join-Path $distDir 'runtime'
if (Test-Path $legacyRuntime) {
    Remove-Item $legacyRuntime -Recurse -Force
}
$legacyPayload = Join-Path $rootDir 'apps\gui\payload.zip'
if (Test-Path $legacyPayload) {
    Remove-Item $legacyPayload -Force
}

$prevRustFlags = $env:RUSTFLAGS
$optFlags = '-C link-arg=/OPT:REF -C link-arg=/OPT:ICF=5 -C link-arg=/DEBUG:NONE'
$env:RUSTFLAGS = if ($prevRustFlags) { "$prevRustFlags $optFlags" } else { $optFlags }

try {
    Write-Host 'Building GlesCode (pure Rust + GPUI)...'
    cargo build --release -p glescode-gui --bin GlesCode
    if ($LASTEXITCODE) { throw 'Cargo build GlesCode failed' }

    $guiOut = Join-Path $distDir 'GlesCode.exe'
    Copy-Item (Join-Path $rootDir 'target\release\GlesCode.exe') $guiOut -Force
    $guiMb = [math]::Round((Get-Item $guiOut).Length / 1MB, 2)
    Write-Host "Built: $guiOut ($guiMb MB)"

    if ($Installer) {
        Write-Host 'Building lightweight Uninstall.exe & GlesCodeSetup.exe (pure Rust + Win32/Direct2D)...'
        cargo build --release -p glescode-installer --bin Uninstall --bin GlesCodeSetup
        if ($LASTEXITCODE) { throw 'Cargo build installer binaries failed' }

        $uninstOut = Join-Path $distDir 'Uninstall.exe'
        Copy-Item (Join-Path $rootDir 'target\release\Uninstall.exe') $uninstOut -Force
        $uninstMb = [math]::Round((Get-Item $uninstOut).Length / 1MB, 2)
        Write-Host "Built: $uninstOut ($uninstMb MB)"

        Write-Host 'Building gles-pack (BCJ + Zstd overlay packer)...'
        cargo build --release -p glescode-installer --bin gles-pack --features pack-mt
        if ($LASTEXITCODE) { throw 'Cargo build gles-pack failed' }

        $stageDir = Join-Path $rootDir '.cache\installer-stage'
        if (Test-Path $stageDir) { Remove-Item $stageDir -Recurse -Force }
        New-Item -ItemType Directory -Force $stageDir | Out-Null
        try {
            Copy-Item $guiOut (Join-Path $stageDir 'GlesCode.exe') -Force
            Copy-Item $uninstOut (Join-Path $stageDir 'Uninstall.exe') -Force
            Copy-Item (Join-Path $rootDir 'LICENSE') (Join-Path $stageDir 'LICENSE') -Force
            Copy-Item (Join-Path $rootDir 'notices') (Join-Path $stageDir 'notices') -Recurse -Force

            New-Item -ItemType Directory -Force $releaseDir | Out-Null
            $setupName = "GlesCode-$appVersion-win-x64-setup.exe"
            $setupOut = Join-Path $releaseDir $setupName

            & (Join-Path $rootDir 'target\release\gles-pack.exe') `
                --stub (Join-Path $rootDir 'target\release\GlesCodeSetup.exe') `
                --stage $stageDir `
                --out $setupOut `
                --level $CompressionLevel
            if ($LASTEXITCODE) { throw 'gles-pack failed' }

            $setupHash = (Get-FileHash $setupOut -Algorithm SHA256).Hash
            [System.IO.File]::WriteAllText(
                (Join-Path $releaseDir 'SHA256.txt'),
                "$setupHash  $setupName`r`n",
                (New-Object System.Text.UTF8Encoding($false))
            )
            $setupMb = [math]::Round((Get-Item $setupOut).Length / 1MB, 2)
            $installedMb = [math]::Round(((Get-Item $guiOut).Length + (Get-Item $uninstOut).Length) / 1MB, 2)
            Write-Host "Setup package generated: $setupOut ($setupMb MB, installed total: ~$installedMb MB)"
            Write-Host "SHA256: $setupHash"
        } finally {
            Remove-Item $stageDir -Recurse -Force -ErrorAction SilentlyContinue
        }
    }
} finally {
    if ($null -eq $prevRustFlags) {
        Remove-Item Env:RUSTFLAGS -ErrorAction SilentlyContinue
    } else {
        $env:RUSTFLAGS = $prevRustFlags
    }
}
