# Configure sign-in startup for an existing portable Windows installation.
# This does not configure audio devices; save those in Recorder > Input monitoring.
[CmdletBinding(DefaultParameterSetName='Enable')]
param(
  [Parameter(Mandatory=$true, ParameterSetName='Enable')][string]$Executable,
  [Parameter(Mandatory=$true, ParameterSetName='Disable')][switch]$Disable
)
$ErrorActionPreference = 'Stop'
$startup = [Environment]::GetFolderPath('Startup')
$link = Join-Path $startup 'OpenFader.lnk'
if ($Disable) {
  if (Test-Path -LiteralPath $link) { Remove-Item -LiteralPath $link }
  Write-Output 'OpenFader sign-in startup disabled.'
  exit 0
}
$path = (Resolve-Path -LiteralPath $Executable).Path
if ([IO.Path]::GetFileName($path) -ne 'openfader.exe') {
  throw 'Choose the OpenFader desktop executable, openfader.exe.'
}
$shell = New-Object -ComObject WScript.Shell
$shortcut = $shell.CreateShortcut($link)
$shortcut.TargetPath = $path
$shortcut.Arguments = '--start-in-tray'
$shortcut.WorkingDirectory = Split-Path -Parent $path
$shortcut.Save()
Write-Output "OpenFader will start when this Windows user signs in: $path"
