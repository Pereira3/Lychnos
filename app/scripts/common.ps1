# Shared settings and helpers. Dot-sourced by the other scripts.
# Compatible with Windows PowerShell 5.1 (the version built into Windows).

$ErrorActionPreference = 'Continue'
$env:WSL_UTF8 = '1'   # make wsl.exe print UTF-8 instead of UTF-16

# Layout:  <Root>\app\{docker,scripts,models.json}  (project files)
#          <Root>\data\{.env,state.json,models.ini,diagnose.txt}  (generated per PC)
$Root       = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)
$AppPath    = Join-Path $Root 'app'
$DataDir    = Join-Path $Root 'data'
$StateFile  = Join-Path $DataDir 'state.json'
$ModelsIni  = Join-Path $DataDir 'models.ini'
$Distro     = 'local-ai'
$WslStore   = Join-Path $env:LOCALAPPDATA 'local-ai'      # distro disk lives here
$DistroDir  = Join-Path $WslStore 'wsl'
$ModelKeep  = Join-Path $env:USERPROFILE 'local-ai-models'  # optional model copies kept by Uninstall
$WslConfig  = Join-Path $env:USERPROFILE '.wslconfig'
$StartupLnk = Join-Path ([Environment]::GetFolderPath('Startup')) 'Local AI.lnk'
$WebUiUrl   = 'http://localhost:3000'
$ApiUrl     = 'http://localhost:8081'

New-Item -ItemType Directory -Force -Path $DataDir | Out-Null

# Default model = first model section in data\models.ini (Setup writes only downloaded models there).
function Get-DefaultModel {
    if (-not (Test-Path $ModelsIni)) { return $null }
    foreach ($l in Get-Content $ModelsIni) {
        if ($l -match '^\[(.+)\]$' -and $Matches[1] -ne '*') { return $Matches[1] }
    }
    return $null
}

function Write-Step([string]$m) { Write-Host "`n==> $m" -ForegroundColor Cyan }
function Write-Ok([string]$m)   { Write-Host "  [OK] $m" -ForegroundColor Green }
function Write-Note([string]$m) { Write-Host "  [!]  $m" -ForegroundColor Yellow }
function Write-Fail([string]$m) { Write-Host "  [X]  $m" -ForegroundColor Red }

function Read-YesNo([string]$Question, [bool]$Default = $true) {
    $hint = '[y/N]'
    if ($Default) { $hint = '[Y/n]' }
    $a = Read-Host "  $Question $hint"
    if ([string]::IsNullOrWhiteSpace($a)) { return $Default }
    return $a.Trim().ToLower().StartsWith('y')
}

# C:\Users\me\Desktop\local-ai -> /mnt/c/Users/me/Desktop/local-ai
function Get-WslPath([string]$WinPath) {
    $full = (Resolve-Path $WinPath).Path
    return '/mnt/' + $full.Substring(0, 1).ToLower() + ($full.Substring(2) -replace '\\', '/')
}

function Test-WslReady {
    & wsl.exe --version *> $null
    return ($LASTEXITCODE -eq 0)
}

function Get-Distros {
    if (-not (Test-WslReady)) { return @() }
    $out = & wsl.exe --list --quiet 2>$null
    return @($out | ForEach-Object { ($_ -replace "`0", '').Trim() } | Where-Object { $_ })
}

function Test-DistroExists { return ((Get-Distros) -contains $Distro) }

# Run a command as root inside the distro, from the project folder.
function Invoke-Distro {
    & wsl.exe -d $Distro -u root --cd (Get-WslPath $Root) -- @args | Out-Host
    return $LASTEXITCODE
}

# "docker compose <args>" for this project (inside the distro).
function Invoke-Compose { return (Invoke-Distro bash app/scripts/dc.sh @args) }

# Moves files from the old flat layout (before app\ and data\ existed) and removes old launchers.
function Move-OldLayout {
    $moves = @{ '.state.json' = 'state.json'; '.env' = '.env'; 'config\models.ini' = 'models.ini'; 'diagnose.txt' = 'diagnose.txt' }
    foreach ($k in $moves.Keys) {
        $old = Join-Path $Root $k; $new = Join-Path $DataDir $moves[$k]
        if ((Test-Path $old) -and -not (Test-Path $new)) { Move-Item $old $new -Force }
    }
    $obsolete = 'Setup.cmd', 'Start AI.cmd', 'Stop AI.cmd', 'Logs.cmd', 'Diagnose.cmd', 'Uninstall.cmd',
                'docker-compose.yml', 'compose.nvidia.yml', 'models.json', '.state.json', '.env', 'diagnose.txt', 'config', 'scripts'
    foreach ($o in $obsolete) {
        $p = Join-Path $Root $o
        if (Test-Path $p) { Remove-Item $p -Recurse -Force -ErrorAction SilentlyContinue }
    }
    foreach ($h in '.gitignore', '.gitattributes') {
        $p = Join-Path $Root $h
        if (Test-Path $p) { (Get-Item $p -Force).Attributes = 'Hidden' }
    }
}

function Get-KeepAlive {
    return @(Get-CimInstance Win32_Process -Filter "Name='wsl.exe'" -ErrorAction SilentlyContinue |
        Where-Object { $_.CommandLine -like "*-d $Distro*sleep infinity*" })
}

function Stop-KeepAlive {
    foreach ($p in Get-KeepAlive) { Stop-Process -Id $p.ProcessId -Force -ErrorAction SilentlyContinue }
}

# Runs a block of PowerShell code in an elevated (admin) window and waits for it.
function Invoke-Elevated([string]$Code) {
    $tmp = Join-Path $env:TEMP ("local-ai-admin-" + [guid]::NewGuid().ToString() + '.ps1')
    Set-Content -Path $tmp -Value $Code -Encoding UTF8
    try {
        $p = Start-Process powershell.exe -Verb RunAs -Wait -PassThru `
            -ArgumentList @('-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', "`"$tmp`"")
        return $p.ExitCode
    } catch {
        Write-Fail "Administrator permission was not granted."
        return -1
    } finally {
        Remove-Item $tmp -Force -ErrorAction SilentlyContinue
    }
}

# ---------- state (what this project changed on the PC) ----------
function New-State {
    return [pscustomobject]@{
        createdAt             = (Get-Date).ToString('s')
        wslInstalledByProject = $false
        featuresBefore        = $null
        wslconfigChanged      = $false
        wslconfigExisted      = $false
        wslconfigMemoryLine   = $null
        distroCreated         = $false
        autostart             = $false
        mode                  = $null
        model                 = $null
    }
}
function Get-State {
    if (Test-Path $StateFile) { return (Get-Content $StateFile -Raw | ConvertFrom-Json) }
    return $null
}
function Save-State($State) {
    $State | ConvertTo-Json -Depth 5 | Set-Content -Path $StateFile -Encoding UTF8
}

# ---------- .wslconfig memory ----------
function Get-WslConfigMemoryLine {
    if (-not (Test-Path $WslConfig)) { return $null }
    $line = Get-Content $WslConfig | Where-Object { $_ -match '^\s*memory\s*=' } | Select-Object -First 1
    return $line
}

function Get-WslMemoryGB([int]$TotalGB) {
    $line = Get-WslConfigMemoryLine
    if ($line -and $line -match '=\s*(\d+)\s*(GB|MB)?') {
        $v = [int]$Matches[1]
        if ($Matches[2] -eq 'MB') { $v = [math]::Floor($v / 1024) }
        return $v
    }
    return [int][math]::Floor($TotalGB / 2)   # WSL default: 50% of RAM
}

function Set-WslMemoryLine([string]$NewLine) {
    # $NewLine = $null removes the memory line.
    $lines = @()
    if (Test-Path $WslConfig) { $lines = @(Get-Content $WslConfig) }
    $out = New-Object System.Collections.Generic.List[string]
    $done = $false
    foreach ($l in $lines) {
        if ($l -match '^\s*memory\s*=') {
            if ($NewLine -and -not $done) { $out.Add($NewLine); $done = $true }
            continue
        }
        $out.Add($l)
        if (-not $done -and $NewLine -and $l -match '^\s*\[wsl2\]\s*$') { $out.Add($NewLine); $done = $true }
    }
    if ($NewLine -and -not $done) { $out.Add('[wsl2]'); $out.Add($NewLine) }
    Set-Content -Path $WslConfig -Value $out -Encoding ASCII
}
