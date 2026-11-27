# Shows live logs (model downloads, errors). Close the window or press Ctrl+C to exit.
. "$PSScriptRoot\common.ps1"

if (-not (Test-DistroExists)) { Write-Fail 'Local AI is not installed.'; exit 1 }
& wsl.exe -d $Distro -u root --cd (Get-WslPath $Root) -- bash app/scripts/dc.sh logs -f --tail 100
