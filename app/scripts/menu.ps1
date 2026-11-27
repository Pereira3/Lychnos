# Local AI menu - the single entry point (opened by 'Local AI.cmd').
. "$PSScriptRoot\common.ps1"
Move-OldLayout
$Host.UI.RawUI.WindowTitle = 'Local AI'

function Wait-Return { Read-Host "`n  Press Enter to return to the menu" | Out-Null }

while ($true) {
    $state     = Get-State
    $installed = Test-DistroExists
    $complete  = [bool]($state -and $state.setupComplete -and $installed)
    $model     = Get-DefaultModel
    $running   = $false
    if ($installed -and @(Get-KeepAlive).Count -gt 0) {
        try { Invoke-WebRequest $WebUiUrl -UseBasicParsing -TimeoutSec 3 | Out-Null; $running = $true } catch { }
    }

    Clear-Host
    Write-Host ''
    Write-Host '  LOCAL AI' -ForegroundColor White
    Write-Host '  ------------------------------------------------'
    if (-not $installed)     { Write-Host '  Status: not installed - choose 3 (Setup)' -ForegroundColor Yellow }
    elseif (-not $complete)  { Write-Host '  Status: setup NOT complete - choose 3 (Setup) to continue' -ForegroundColor Yellow }
    elseif ($running)        { Write-Host "  Status: RUNNING at $WebUiUrl" -ForegroundColor Green }
    else                     { Write-Host '  Status: installed, stopped' -ForegroundColor Gray }
    if ($model) { Write-Host "  Model:  $model" -ForegroundColor Gray }
    Write-Host ''
    Write-Host '   1) Start  (opens the chat when the model is ready)'
    Write-Host '   2) Stop   (frees memory; models and chats are kept)'
    Write-Host '   3) Setup  (install, continue, or add/change model)'
    Write-Host '   4) Logs   (opens in a new window)'
    Write-Host '   5) Diagnose (saves data\diagnose.txt)'
    Write-Host '   6) Clear data (chats and/or models; keeps the installation)'
    Write-Host '   7) Uninstall everything'
    Write-Host '   0) Exit'
    $c = Read-Host "`n  Choose"

    switch ($c) {
        '1' { & "$PSScriptRoot\start.ps1"; Wait-Return }
        '2' { & "$PSScriptRoot\stop.ps1";  Wait-Return }
        '3' { & "$PSScriptRoot\setup.ps1"; Wait-Return }
        '4' {
            if (-not $installed) { Write-Fail 'Not installed yet.'; Wait-Return }
            else { Start-Process powershell.exe -ArgumentList @('-NoProfile', '-ExecutionPolicy', 'Bypass', '-NoExit', '-File', "`"$PSScriptRoot\logs.ps1`"") }
        }
        '5' {
            if (-not $installed) { Write-Fail 'Not installed yet.' }
            else {
                Write-Host '  Collecting diagnostics (up to ~2 minutes)...'
                Invoke-Distro bash app/scripts/diagnose.sh | Out-Null
                Write-Ok "Saved to $(Join-Path $DataDir 'diagnose.txt')"
            }
            Wait-Return
        }
        '6' { & "$PSScriptRoot\clear-data.ps1"; Wait-Return }
        '7' { & "$PSScriptRoot\uninstall.ps1"; if (-not (Test-Path $Root)) { exit 0 } }
        '0' { exit 0 }
    }
}
