param([switch]$Installer)
$ErrorActionPreference = 'Stop'
Set-Location $PSScriptRoot
$version = '1.143.17232'
$appVersion = '0.1.0'
$hash = '391348e8fcecce9a6a14907d9663d5d0a67726abb2a001a71aaabe2616613489'
$archive = '.cache/web.gz'
$rootDir = $PSScriptRoot
$runtimeDir = Join-Path $rootDir 'dist\runtime'
New-Item -ItemType Directory -Force .cache, dist | Out-Null
if (!(Test-Path $archive) -or (Get-FileHash $archive).Hash -ne $hash) {
    Invoke-WebRequest "https://github.com/VSCodium/vscodium/releases/download/$version/vscodium-reh-web-win32-x64-$version.tar.gz" -OutFile $archive
}
if ((Get-FileHash $archive).Hash -ne $hash) { throw 'VSCodium checksum mismatch' }
if (Test-Path $runtimeDir) {
    try {
        Remove-Item $runtimeDir -Recurse -Force
    } catch {
        throw "Failed to clean dist\runtime. Close GlesCode first. ($($_.Exception.Message))"
    }
}
New-Item -ItemType Directory -Force $runtimeDir | Out-Null
tar.exe -xf $archive -C $runtimeDir
if ($LASTEXITCODE) { throw 'Extraction failed. Close GlesCode first.' }
& .\dist\runtime\node.exe apps/gui/workbench/adapt.mjs
if ($LASTEXITCODE) { throw 'Code OSS adaptation failed' }

$iconFile = Join-Path $rootDir 'apps\gui\icon.ico'
$sysoTargets = @(
    (Join-Path $rootDir 'apps\gui\rsrc_windows_amd64.syso')
)
if ($Installer) {
    $sysoTargets += @(
        (Join-Path $rootDir 'apps\gui\installer\uninstall\rsrc_windows_amd64.syso'),
        (Join-Path $rootDir 'apps\gui\installer\setup\rsrc_windows_amd64.syso')
    )
}
$payloadZip = Join-Path $rootDir 'apps\gui\installer\setup\payload.zip'
try {
    foreach ($syso in $sysoTargets) {
        go -C apps/gui run ./tools/syso -ico $iconFile -out $syso
        if ($LASTEXITCODE) { throw "Icon resource generation failed: $syso" }
    }
    go -C apps/gui build -trimpath -ldflags "-s -w -H windowsgui -X main.appVersion=$appVersion" -o ../../dist/GlesCode.exe .
    if ($LASTEXITCODE) { throw 'Go build failed' }
    if ($Installer) {
        go -C apps/gui build -trimpath -ldflags "-s -w -H windowsgui -X main.version=$appVersion" -o ../../dist/Uninstall.exe ./installer/uninstall
        if ($LASTEXITCODE) { throw 'Uninstaller build failed' }
        $releaseDir = Join-Path $rootDir 'release'
        New-Item -ItemType Directory -Force $releaseDir | Out-Null
        go -C apps/gui run ./installer/pack `
            -app (Join-Path $rootDir 'dist\GlesCode.exe') `
            -uninstaller (Join-Path $rootDir 'dist\Uninstall.exe') `
            -runtime $runtimeDir `
            -license (Join-Path $rootDir 'LICENSE') `
            -notices (Join-Path $rootDir 'notices') `
            -out $payloadZip
        if ($LASTEXITCODE) { throw 'Payload pack failed' }
        $setupName = "GlesCode-$appVersion-win-x64-setup.exe"
        $setupOut = Join-Path $releaseDir $setupName
        go -C apps/gui build -tags installer -trimpath -ldflags "-s -w -H windowsgui -X main.version=$appVersion" -o $setupOut ./installer/setup
        if ($LASTEXITCODE) { throw 'Setup build failed' }
        $setupHash = (Get-FileHash $setupOut -Algorithm SHA256).Hash
        [System.IO.File]::WriteAllText((Join-Path $releaseDir 'SHA256.txt'), "$setupHash  $setupName`r`n", (New-Object System.Text.UTF8Encoding($false)))
        Write-Host "Setup package generated: $setupOut"
        Write-Host "SHA256: $setupHash"
    }
} finally {
    Remove-Item $payloadZip -Force -ErrorAction SilentlyContinue
    foreach ($syso in $sysoTargets) {
        Remove-Item $syso -Force -ErrorAction SilentlyContinue
    }
}
