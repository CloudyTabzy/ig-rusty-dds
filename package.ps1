param(
    [switch]$Install
)

$ErrorActionPreference = 'Stop'

$root = $PSScriptRoot
$pluginId = 'Plugin_RustyDds'
$dllPath = Join-Path $root 'target\release\ig_rusty_dds.dll'
$manifestPath = Join-Path $root 'igplugin.json'

if (-not (Test-Path $dllPath)) {
    throw "Release DLL not found at $dllPath. Run 'cargo build --release' first."
}

$distDir = Join-Path $root 'dist'
$stageDir = Join-Path $distDir $pluginId
$zipPath = Join-Path $distDir 'ig_rusty_dds_win-x64.igplugin.zip'

if (Test-Path $stageDir) { Remove-Item $stageDir -Recurse -Force }
if (Test-Path $zipPath) { Remove-Item $zipPath -Force }

New-Item -ItemType Directory -Path $stageDir -Force | Out-Null
Copy-Item $manifestPath (Join-Path $stageDir 'igplugin.json')
Copy-Item $dllPath (Join-Path $stageDir 'ig_rusty_dds.dll')

Compress-Archive -Path $stageDir -DestinationPath $zipPath
Write-Output "Packaged: $zipPath"

if ($Install) {
    $targetDir = Join-Path $env:LocalAppData "ImageGlass\_plugins\$pluginId"
    New-Item -ItemType Directory -Path $targetDir -Force | Out-Null
    Copy-Item (Join-Path $stageDir 'igplugin.json') (Join-Path $targetDir 'igplugin.json') -Force
    Copy-Item (Join-Path $stageDir 'ig_rusty_dds.dll') (Join-Path $targetDir 'ig_rusty_dds.dll') -Force
    Write-Output "Installed to: $targetDir"
}
