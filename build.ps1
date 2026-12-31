param([switch]$Installer)
$ErrorActionPreference = 'Stop'
Set-Location $PSScriptRoot
$version = '1.143.17232'
$appVersion = '0.1.0'
$hash = '391348e8fcecce9a6a14907d9663d5d0a67726abb2a001a71aaabe2616613489'
$archive = '.cache/web.gz'
New-Item -ItemType Directory -Force .cache,dist/runtime | Out-Null
if (!(Test-Path $archive) -or (Get-FileHash $archive).Hash -ne $hash) {
    Invoke-WebRequest "https://github.com/VSCodium/vscodium/releases/download/$version/vscodium-reh-web-win32-x64-$version.tar.gz" -OutFile $archive
}
if ((Get-FileHash $archive).Hash -ne $hash) { throw 'VSCodium checksum mismatch' }
tar.exe -xf $archive -C dist/runtime
if ($LASTEXITCODE) { throw 'Extraction failed. Close GlesCode first.' }
& .\dist\runtime\node.exe apps/gui/workbench/adapt.mjs
if ($LASTEXITCODE) { throw 'Code OSS adaptation failed' }
go -C apps/gui build -trimpath -ldflags "-s -w -H windowsgui -X main.appVersion=$appVersion" -o ../../dist/GlesCode.exe .
if ($LASTEXITCODE) { throw 'Go build failed' }
if ($Installer) {
    go -C apps/gui build -trimpath -ldflags "-s -w -H windowsgui -X main.version=$appVersion" -o ../../dist/Uninstall.exe ./installer/uninstall
    if ($LASTEXITCODE) { throw 'Uninstaller build failed' }
    $rootDir = $PSScriptRoot
    $payloadZip = Join-Path $rootDir 'apps\gui\installer\setup\payload.zip'
    $releaseDir = Join-Path $rootDir 'release'
    New-Item -ItemType Directory -Force $releaseDir | Out-Null
    try {
        go -C apps/gui run ./installer/pack `
            -app (Join-Path $rootDir 'dist\GlesCode.exe') `
            -uninstaller (Join-Path $rootDir 'dist\Uninstall.exe') `
            -runtime (Join-Path $rootDir 'dist\runtime') `
            -license (Join-Path $rootDir 'LICENSE') `
            -notices (Join-Path $rootDir 'notices') `
            -out $payloadZip
        if ($LASTEXITCODE) { throw 'Payload pack failed' }
        $setupOut = Join-Path $releaseDir "GlesCode-$appVersion-win-x64-setup.exe"
        go -C apps/gui build -tags installer -trimpath -ldflags "-s -w -H windowsgui -X main.version=$appVersion" -o $setupOut ./installer/setup
        if ($LASTEXITCODE) { throw 'Setup build failed' }
    } finally {
        Remove-Item $payloadZip -Force -ErrorAction SilentlyContinue
    }
    Write-Host "Setup package generated: $setupOut"
}
