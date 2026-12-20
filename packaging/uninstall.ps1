param(
    [switch]$PurgeSettings,
    [string]$InstallDirectory = (Join-Path $env:LOCALAPPDATA 'Programs\GlassDock')
)

$ErrorActionPreference = 'Stop'
if (Get-Process -Name 'glassdock' -ErrorAction SilentlyContinue) {
    throw 'Cerrá GlassDock desde su menú contextual y volvé a ejecutar la desinstalación.'
}

$installPath = [System.IO.Path]::GetFullPath($InstallDirectory)
$defaultInstall = [System.IO.Path]::GetFullPath((Join-Path $env:LOCALAPPDATA 'Programs\GlassDock'))
if ($installPath -ne $defaultInstall) {
    throw "La ruta de instalación no coincide con la ruta predeterminada: $installPath"
}
if ((Test-Path -LiteralPath $installPath) -and ((Get-Item -LiteralPath $installPath -Force).Attributes -band [IO.FileAttributes]::ReparsePoint)) {
    throw 'La carpeta de instalación es un enlace; se detuvo la desinstalación para proteger archivos externos.'
}

$runKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
Remove-ItemProperty -LiteralPath $runKey -Name 'GlassDock' -ErrorAction SilentlyContinue
$shortcut = Join-Path $env:APPDATA 'Microsoft\Windows\Start Menu\Programs\GlassDock\GlassDock.lnk'
Remove-Item -LiteralPath $shortcut -Force -ErrorAction SilentlyContinue
Remove-Item -LiteralPath (Split-Path -Parent $shortcut) -Force -ErrorAction SilentlyContinue
Remove-Item -LiteralPath $installPath -Recurse -Force -ErrorAction SilentlyContinue

if ($PurgeSettings) {
    $dataDir = Join-Path $env:APPDATA 'GlassDock'
    if ((Test-Path -LiteralPath $dataDir) -and ((Get-Item -LiteralPath $dataDir -Force).Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        throw 'La carpeta de datos es un enlace; se conservó para proteger archivos externos.'
    }
    Remove-Item -LiteralPath $dataDir -Recurse -Force -ErrorAction SilentlyContinue
    Write-Host 'GlassDock fue desinstalado y se eliminaron sus ajustes y datos locales.'
} else {
    Write-Host 'GlassDock fue desinstalado. Se conservaron los ajustes y datos en %APPDATA%\GlassDock.'
    Write-Host 'Para eliminarlos también, ejecutá uninstall.ps1 -PurgeSettings antes de quitar el paquete.'
}
