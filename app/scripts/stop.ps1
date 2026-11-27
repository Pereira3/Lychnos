# Stops Local AI and frees its memory. Models and chats are kept.
. "$PSScriptRoot\common.ps1"

if (-not (Test-DistroExists)) { Write-Note 'Local AI is not installed.'; exit 0 }

Invoke-Compose down | Out-Null
Stop-KeepAlive
& wsl.exe --terminate $Distro | Out-Null
Write-Ok 'Local AI stopped'
