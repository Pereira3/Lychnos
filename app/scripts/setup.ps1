# Local AI - setup. Safe to run again: every step checks what is already done.
. "$PSScriptRoot\common.ps1"

Write-Host ''
Write-Host '  Local AI setup  (llama.cpp + Open WebUI in a dedicated WSL distro)' -ForegroundColor White
Write-Host '  -----------------------------------------------------------------'

$state = Get-State
if (-not $state) { $state = New-State }
elseif (-not $state.setupComplete) { Write-Note 'A previous setup did not finish - continuing where it stopped.' }
$state | Add-Member -NotePropertyName setupComplete -NotePropertyValue $false -Force
Save-State $state

function Show-Banner([string]$Title, [string]$Color, [string[]]$Lines) {
    Write-Host ''
    Write-Host ('  ' + ('=' * 64)) -ForegroundColor $Color
    Write-Host "  $Title" -ForegroundColor $Color
    foreach ($l in $Lines) { Write-Host "  $l" }
    Write-Host ('  ' + ('=' * 64)) -ForegroundColor $Color
}
function Stop-Setup([string]$Reason) {
    Save-State $state
    Show-Banner 'SETUP NOT COMPLETE - Local AI is not ready to use' Red @($Reason, "Fix the issue above, then open 'Local AI.cmd' and choose Setup again (finished steps are skipped).")
    exit 1
}

# ---------------------------------------------------------------- 1. WSL
Write-Step 'Checking WSL'
if (Test-WslReady) {
    Write-Ok 'WSL is installed'
} else {
    if ($state.wslInstalledByProject) {
        Stop-Setup 'WSL was installed earlier but is not working yet. Restart Windows, then run Setup again.'
    }
    Write-Note 'WSL is not installed. It will be installed now (needs administrator permission and a restart).'
    if (-not (Read-YesNo 'Install WSL?')) { Stop-Setup 'WSL is required.' }

    $snap = Join-Path $env:TEMP 'local-ai-features.json'
    $code = @'
$r = @{}
foreach ($f in 'VirtualMachinePlatform', 'Microsoft-Windows-Subsystem-Linux') {
    try { $r[$f] = (Get-WindowsOptionalFeature -Online -FeatureName $f).State.ToString() } catch { $r[$f] = 'Unknown' }
}
$r | ConvertTo-Json | Set-Content -Path '__SNAP__' -Encoding UTF8
wsl.exe --install --no-distribution
exit $LASTEXITCODE
'@ -replace '__SNAP__', $snap
    $rc = Invoke-Elevated $code
    if (Test-Path $snap) {
        $state.featuresBefore = Get-Content $snap -Raw | ConvertFrom-Json
        Remove-Item $snap -Force
    }
    if ($rc -ne 0) { Stop-Setup "WSL installation failed (code $rc)." }
    $state.wslInstalledByProject = $true
    Save-State $state
    Write-Ok 'WSL installed'
    Show-Banner 'SETUP PAUSED - restart needed' Yellow @("Restart Windows now, then open 'Local AI.cmd' and choose Setup to continue.")
    exit 0
}

# ---------------------------------------------------------------- 2. Hardware
Write-Step 'Detecting hardware'
$ramGB = [int][math]::Round((Get-CimInstance Win32_ComputerSystem).TotalPhysicalMemory / 1GB)
Write-Ok "System RAM: $ramGB GB"

$gpu = $null
$smi = Get-Command nvidia-smi.exe -ErrorAction SilentlyContinue
if ($smi) {
    $line = & $smi.Source --query-gpu=name,memory.total --format=csv,noheader,nounits 2>$null | Select-Object -First 1
    if ($LASTEXITCODE -eq 0 -and $line) {
        $p = $line.Split(',')
        $gpu = [pscustomobject]@{ Name = $p[0].Trim(); VramGB = [int][math]::Floor([int]$p[1].Trim() / 1024) }
    }
}

$mode = 'cpu'
if ($gpu) {
    Write-Ok "NVIDIA GPU: $($gpu.Name) ($($gpu.VramGB) GB VRAM)"
    if (Read-YesNo 'Use the NVIDIA GPU?') { $mode = 'nvidia' }
} else {
    Write-Ok 'No NVIDIA GPU found - running on CPU'
}
$state.mode = $mode

# ---------------------------------------------------------------- 3. Model choice
$catalog = (Get-Content (Join-Path $AppPath 'models.json') -Raw | ConvertFrom-Json).models
$overhead = 2.5   # Docker + Open WebUI inside WSL

function Get-Budget([int]$WslGB) {
    if ($mode -eq 'nvidia') { return [double]$gpu.VramGB - 0.5 }
    return [double]$WslGB - $overhead
}
function Get-Fitting([double]$Budget) {
    $scoreProp = "$($mode)_score" -replace 'nvidia', 'gpu'
    return @($catalog | Where-Object { $_.need_gb -le $Budget -and $_.$scoreProp -gt 0 } |
        Sort-Object -Property @{ Expression = { $_.$scoreProp }; Descending = $true })
}

Write-Step 'Choosing a model'
$wslGB = Get-WslMemoryGB $ramGB
Write-Ok "Memory available to WSL: $wslGB GB"

# CPU mode: offer to give WSL more RAM if that unlocks a better model.
if ($mode -eq 'cpu') {
    $bigger = [int][math]::Floor($ramGB * 0.75)
    $now  = @(Get-Fitting (Get-Budget $wslGB))
    $more = @(Get-Fitting (Get-Budget $bigger))
    if ($bigger -gt $wslGB -and $more.Count -gt 0 -and ($now.Count -eq 0 -or $more[0].id -ne $now[0].id)) {
        Write-Note "Giving WSL $bigger GB (instead of $wslGB GB) would allow a better model: $($more[0].name)."
        Write-Note 'This changes %USERPROFILE%\.wslconfig (restored on uninstall) and restarts WSL.'
        if (Read-YesNo "Allow WSL to use $bigger GB?") {
            if (-not $state.wslconfigChanged) {
                $state.wslconfigExisted    = (Test-Path $WslConfig)
                $state.wslconfigMemoryLine = Get-WslConfigMemoryLine
                $state.wslconfigChanged    = $true
                Save-State $state
            }
            Set-WslMemoryLine "memory=${bigger}GB"
            & wsl.exe --shutdown
            $wslGB = $bigger
            Write-Ok "WSL memory set to $bigger GB"
        }
    }
}

$budget  = Get-Budget $wslGB
$fitting = @(Get-Fitting $budget)
if ($fitting.Count -eq 0) {
    Write-Note 'Very little memory available; using the smallest model (it may be slow or fail).'
    $fitting = @($catalog | Sort-Object need_gb | Select-Object -First 1)
}

$choice = $fitting[0]
Write-Host ''
Write-Host "  Recommended: $($choice.name)  (~$($choice.download_gb) GB download) - $($choice.notes)" -ForegroundColor White
$a = Read-Host '  [Enter] accept   [L] list other options'
if ($a -match '^[lL]') {
    for ($i = 0; $i -lt $fitting.Count; $i++) {
        $m = $fitting[$i]
        Write-Host ("   {0}) {1,-26} {2,5} GB  {3}" -f ($i + 1), $m.name, $m.download_gb, $m.notes)
    }
    $n = Read-Host '  Number'
    if ($n -match '^\d+$' -and [int]$n -ge 1 -and [int]$n -le $fitting.Count) { $choice = $fitting[[int]$n - 1] }
}
$state.model = $choice.id
Save-State $state
Write-Ok "Default model: $($choice.name)"

# Context window: larger when there is spare memory.
$ctx = 8192
if (($budget - $choice.need_gb) -ge 4) { $ctx = 16384 }
$ngl = 0
if ($mode -eq 'nvidia') { $ngl = 999 }

# models.ini lists only models that are fully downloaded, so the chat UI never
# offers a model that would first have to download in the background.
function Write-ModelsIni([string[]]$Ids) {
    $ini = New-Object System.Collections.Generic.List[string]
    $ini.Add('version = 1'); $ini.Add('')
    $ini.Add('[*]'); $ini.Add("ctx-size = $ctx"); $ini.Add("n-gpu-layers = $ngl"); $ini.Add('')
    $ordered = @($Ids | Where-Object { $_ -eq $choice.id }) + @($Ids | Where-Object { $_ -ne $choice.id })
    foreach ($id in $ordered) {
        $ini.Add("[$id]")
        $ini.Add("model = /models/$id.gguf")
        if ($id -eq $choice.id) { $ini.Add('load-on-startup = true') }
        $ini.Add('')
    }
    [IO.File]::WriteAllText($ModelsIni, ($ini -join "`n"))
}
if (-not (Test-Path $ModelsIni)) { Write-ModelsIni @() }

$composeFiles = 'docker-compose.yml'
if ($mode -eq 'nvidia') { $composeFiles += ':compose.nvidia.yml' }
[IO.File]::WriteAllText((Join-Path $DataDir '.env'), "COMPOSE_FILE=$composeFiles`n")

# ---------------------------------------------------------------- 4. Distro
Write-Step "Preparing the '$Distro' WSL distro"
if (-not (Test-DistroExists)) {
    Write-Host '  Downloading Ubuntu 24.04 for WSL...'
    New-Item -ItemType Directory -Force -Path $WslStore | Out-Null
    & wsl.exe --install Ubuntu-24.04 --name $Distro --location $DistroDir --no-launch
    if (-not (Test-DistroExists)) {
        # Most likely an old WSL version. Updating it needs administrator permission.
        Write-Note 'Could not create the distro - WSL is probably out of date.'
        if (Read-YesNo 'Update WSL now? (Windows will ask for administrator permission)') {
            & wsl.exe --update
            & wsl.exe --install Ubuntu-24.04 --name $Distro --location $DistroDir --no-launch
        }
        if (-not (Test-DistroExists)) {
            Stop-Setup "Could not create the distro. Run 'wsl --update' as administrator, then run Setup again."
        }
    }
    $state.distroCreated = $true
    Save-State $state
    Write-Ok 'Distro created'
} else {
    Write-Ok 'Distro already exists'
}

if ((Invoke-Distro bash app/scripts/setup-wsl.sh init) -ne 0) { Stop-Setup 'Distro init failed.' }
Stop-KeepAlive
& wsl.exe --terminate $Distro | Out-Null

Write-Step 'Installing Docker inside the distro'
if ((Invoke-Distro bash app/scripts/setup-wsl.sh install $mode) -ne 0) { Stop-Setup 'Installation inside WSL failed (see messages above).' }
Write-Ok 'Docker ready'

# ---------------------------------------------------------------- 4b. Model download
Write-Step "Downloading $($choice.name) (~$($choice.download_gb) GB)"
Invoke-Compose stop webui llama | Out-Null   # chat UI off; stop any old background download
Invoke-Distro bash app/scripts/models.sh clean-cache | Out-Null
$keepWsl = 'none'
if (Test-Path (Join-Path $ModelKeep "$($choice.id).gguf")) { $keepWsl = Get-WslPath $ModelKeep }
if ((Invoke-Distro bash app/scripts/models.sh download $choice.id $choice.hf $keepWsl) -ne 0) {
    Stop-Setup 'Model download did not finish. Run Setup again to resume, or choose a smaller model ([L] in the model step).'
}
$listFile = Join-Path $env:TEMP 'local-ai-models.txt'
& wsl.exe -d $Distro -u root --cd (Get-WslPath $Root) -- bash app/scripts/models.sh list > $listFile
$downloaded = @(Get-Content $listFile | ForEach-Object { $_.Trim() } | Where-Object { $_ })
Remove-Item $listFile -Force -ErrorAction SilentlyContinue
Write-ModelsIni $downloaded
Write-Ok ("Models available: " + ($downloaded -join ', '))

# ---------------------------------------------------------------- 5. Autostart
Write-Step 'Options'
$wantAuto = Read-YesNo 'Start Local AI automatically when you log in to Windows?' $false
if ($wantAuto) {
    $sh  = New-Object -ComObject WScript.Shell
    $lnk = $sh.CreateShortcut($StartupLnk)
    $lnk.TargetPath  = 'powershell.exe'
    $lnk.Arguments   = "-NoProfile -WindowStyle Hidden -ExecutionPolicy Bypass -File `"$PSScriptRoot\start.ps1`" -NoBrowser"
    $lnk.WindowStyle = 7
    $lnk.Save()
    Write-Ok 'Autostart enabled'
} elseif (Test-Path $StartupLnk) {
    Remove-Item $StartupLnk -Force
}
$state.autostart = $wantAuto
Save-State $state

# ---------------------------------------------------------------- 6. Start + test
Write-Step 'Starting Local AI and testing the model'
& "$PSScriptRoot\start.ps1"
if ($LASTEXITCODE -ne 0) { Stop-Setup 'The model could not be started or did not answer the test question (see above).' }

$state.setupComplete = $true
Save-State $state
Show-Banner 'READY - Local AI is installed and working' Green @(
    "Chat:  $WebUiUrl   (opened in your browser)",
    "API:   $ApiUrl/v1  (OpenAI-compatible)",
    "Everything else (start, stop, logs, uninstall): 'Local AI.cmd'.",
    'Add another model: Local AI.cmd > Setup, then pick it with [L].')
