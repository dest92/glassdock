param(
    [string]$InstallDirectory = (Join-Path $env:LOCALAPPDATA 'Programs\GlassDock')
)

$ErrorActionPreference = 'Stop'
$packageExe = Join-Path $PSScriptRoot 'glassdock.exe'
if (-not (Test-Path -LiteralPath $packageExe -PathType Leaf)) {
    throw "No se encontró glassdock.exe junto al instalador: $PSScriptRoot"
}

$installPath = [System.IO.Path]::GetFullPath($InstallDirectory)
$defaultInstall = [System.IO.Path]::GetFullPath((Join-Path $env:LOCALAPPDATA 'Programs\GlassDock'))
if ($installPath -ne $defaultInstall) {
    throw "La ruta de instalación debe ser la carpeta de usuario predeterminada: $defaultInstall"
}
if ((Test-Path -LiteralPath $installPath) -and ((Get-Item -LiteralPath $installPath -Force).Attributes -band [IO.FileAttributes]::ReparsePoint)) {
    throw 'La carpeta de instalación no puede ser un enlace o punto de reanálisis.'
}
$null = New-Item -ItemType Directory -Path $installPath -Force
Copy-Item -LiteralPath $packageExe -Destination (Join-Path $installPath 'glassdock.exe') -Force
Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'uninstall.ps1') -Destination (Join-Path $installPath 'uninstall.ps1') -Force

$startMenu = Join-Path $env:APPDATA 'Microsoft\Windows\Start Menu\Programs\GlassDock'
$null = New-Item -ItemType Directory -Path $startMenu -Force
$shortcutPath = Join-Path $startMenu 'GlassDock.lnk'
$shell = New-Object -ComObject WScript.Shell
$shortcut = $shell.CreateShortcut($shortcutPath)
$shortcut.TargetPath = Join-Path $installPath 'glassdock.exe'
$shortcut.WorkingDirectory = $installPath
$shortcut.Description = 'Dock liquid glass para Windows 11'
$shortcut.Save()

Write-Host "GlassDock quedó instalado en $installPath"
Write-Host 'Abrilo desde el menú Inicio. El inicio automático se configura dentro de GlassDock.'
