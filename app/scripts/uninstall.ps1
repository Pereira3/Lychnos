# Removes everything this project created on the PC, then deletes the project folder.
. "$PSScriptRoot\common.ps1"
Set-Location $env:TEMP
[Environment]::CurrentDirectory = $env:TEMP

function Wait-Close { Read-Host "`n  Press Enter to close" | Out-Null }

$state = Get-State
if (-not $state) {
    Write-Note 'No setup record (.state.json) found. Only the distro and this folder will be removed; WSL will not be touched.'
    $state = New-State
}

Write-Host ''
Write-Host '  Local AI - uninstall' -ForegroundColor White
Write-Host '  This permanently deletes:'
Write-Host "   - The '$Distro' WSL distro (Docker, NVIDIA toolkit, all models, all chats)"
if ($state.wslconfigChanged) { Write-Host '   - The memory setting this project added to .wslconfig (restored to before)' }
if ($state.autostart -or (Test-Path $StartupLnk)) { Write-Host '   - The autostart shortcut' }
Write-Host "   - This folder: $Root"

# Offer to keep the (large) model files outside the project, so a future Setup doesn't download them again.
$keepModels = $false
if (Test-DistroExists) {
    $size = (& wsl.exe -d $Distro -u root --cd (Get-WslPath $Root) -- bash app/scripts/models.sh size | Select-Object -Last 1)
    if ($size) {
        Write-Host ''
        Write-Host "  Downloaded models use $size. You can keep a copy in $ModelKeep;"
        Write-Host '  a future Setup then copies them from there instead of downloading again.'
        $keepModels = Read-YesNo 'Keep a copy of the models?' $false
    }
}

$ok = Read-Host "`n  Type 'yes' to continue"
if ($ok -ne 'yes') { Write-Host '  Cancelled.'; Wait-Close; exit 0 }

if ($keepModels) {
    Write-Step "Copying models to $ModelKeep"
    New-Item -ItemType Directory -Force -Path $ModelKeep | Out-Null
    if ((Invoke-Distro bash app/scripts/models.sh export (Get-WslPath $ModelKeep)) -ne 0) {
        Write-Fail 'Copying the models failed. Nothing was deleted.'
        Wait-Close; exit 1
    }
}

$report = New-Object System.Collections.Generic.List[object]
function Add-Result([bool]$Ok, [string]$Text) { $report.Add([pscustomobject]@{ Ok = $Ok; Text = $Text }) }

# ---------------------------------------------------------------- distro
Write-Step 'Removing the WSL distro'
Stop-KeepAlive
if (Test-DistroExists) {
    & wsl.exe --terminate $Distro | Out-Null
    & wsl.exe --unregister $Distro | Out-Null
}
Add-Result (-not (Test-DistroExists)) "'$Distro' distro removed (Docker, toolkit, models, chats)"
if ($keepModels) {
    $kept = @(Get-ChildItem $ModelKeep -Filter *.gguf -ErrorAction SilentlyContinue)
    Add-Result ($kept.Count -gt 0) "Models kept on purpose in $ModelKeep (delete that folder to free the space)"
}

if (Test-Path $WslStore) { Remove-Item $WslStore -Recurse -Force -ErrorAction SilentlyContinue }
Add-Result (-not (Test-Path $WslStore)) "Distro files removed ($WslStore)"

# ---------------------------------------------------------------- autostart
if (Test-Path $StartupLnk) { Remove-Item $StartupLnk -Force -ErrorAction SilentlyContinue }
if ($state.autostart) { Add-Result (-not (Test-Path $StartupLnk)) 'Autostart shortcut removed' }

# ---------------------------------------------------------------- .wslconfig
if ($state.wslconfigChanged) {
    Write-Step 'Restoring .wslconfig'
    Set-WslMemoryLine $state.wslconfigMemoryLine
    if (-not $state.wslconfigExisted -and (Test-Path $WslConfig)) {
        $rest = @(Get-Content $WslConfig | Where-Object { $_.Trim() -and $_.Trim() -ne '[wsl2]' })
        if ($rest.Count -eq 0) { Remove-Item $WslConfig -Force }
    }
    $restored = if ($state.wslconfigExisted) { (Get-WslConfigMemoryLine) -eq $state.wslconfigMemoryLine } else { -not (Get-WslConfigMemoryLine) }
    Add-Result $restored '.wslconfig restored to original'
}

# ---------------------------------------------------------------- WSL itself
if ($state.wslInstalledByProject -and (Test-WslReady)) {
    Write-Step 'WSL itself'
    Write-Host '  WSL was installed by this project.'
    $others = @(Get-Distros)
    if ($others.Count -gt 0) {
        Write-Note ("Other WSL distros exist on this PC and would be DELETED with WSL: " + ($others -join ', '))
    }
    if (Read-YesNo 'Also uninstall WSL and turn off the Windows features it enabled? (needs admin + restart)' $false) {
        $features = @()
        if ($state.featuresBefore) {
            foreach ($f in 'VirtualMachinePlatform', 'Microsoft-Windows-Subsystem-Linux') {
                if ($state.featuresBefore.$f -eq 'Disabled') { $features += $f }
            }
        }
        $code = @'
wsl.exe --shutdown
wsl.exe --uninstall
foreach ($f in @(__FEATURES__)) {
    Disable-WindowsOptionalFeature -Online -FeatureName $f -NoRestart -ErrorAction SilentlyContinue | Out-Null
}
exit 0
'@ -replace '__FEATURES__', (($features | ForEach-Object { "'$_'" }) -join ',')
        $rc = Invoke-Elevated $code
        Add-Result ($rc -eq 0) 'WSL uninstalled'
        if ($features.Count -gt 0) { Add-Result ($rc -eq 0) ("Windows features turned off: " + ($features -join ', ') + ' (after restart)') }
    } else {
        Write-Host '  Keeping WSL.'
    }
} elseif (-not $state.wslInstalledByProject) {
    Write-Host "`n  WSL was already on this PC before the project, so it is kept."
}

# ---------------------------------------------------------------- ports
$busy = @(3000, 8081 | Where-Object { Get-NetTCPConnection -LocalPort $_ -State Listen -ErrorAction SilentlyContinue })
Add-Result ($busy.Count -eq 0) 'Ports 3000 and 8081 free'

# ---------------------------------------------------------------- project folder
Write-Step 'Deleting the project folder'
Remove-Item $Root -Recurse -Force -ErrorAction SilentlyContinue
Add-Result (-not (Test-Path $Root)) "Project folder deleted ($Root)"

# ---------------------------------------------------------------- report
Write-Host "`n  Result" -ForegroundColor White
foreach ($r in $report) { if ($r.Ok) { Write-Ok $r.Text } else { Write-Fail $r.Text } }
if (@($report | Where-Object { -not $_.Ok }).Count -eq 0) {
    if ($keepModels) { Write-Host "`n  Everything this project created has been removed, except the model copies you chose to keep." -ForegroundColor Green }
    else { Write-Host "`n  Everything this project created has been removed." -ForegroundColor Green }
} else {
    Write-Host "`n  Some items could not be removed (see above)." -ForegroundColor Yellow
}
if ($state.wslInstalledByProject) { Write-Note 'If WSL was uninstalled, restart Windows to finish.' }
Wait-Close
