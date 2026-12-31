param([switch]$Installer)
$ErrorActionPreference = 'Stop'
Set-Location $PSScriptRoot
$version = '1.143.17232'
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
go -C apps/gui build -trimpath -ldflags '-s -w -H windowsgui' -o ../../dist/GlesCode.exe .
if ($LASTEXITCODE) { throw 'Go build failed' }
if ($Installer) {
    $iscc = "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe"
    if (!(Test-Path $iscc)) { $iscc = (Get-Command ISCC.exe).Source }
    & $iscc /Q apps/gui/installer.iss
    if ($LASTEXITCODE) { throw 'Inno Setup failed' }
}
