# Starts Local AI. The chat UI is only started once the model has answered a test question.
param([switch]$NoBrowser)
. "$PSScriptRoot\common.ps1"

if (-not (Test-DistroExists)) {
    Write-Fail "Local AI is not installed. Choose Setup in 'Local AI.cmd' first."
    exit 1
}
$model = Get-DefaultModel
if (-not $model) {
    Write-Fail "No model has been downloaded yet. Choose Setup in 'Local AI.cmd' to download one."
    exit 1
}

# WSL shuts a distro down when nothing is attached to it; a hidden
# "sleep infinity" process keeps it (and the containers) running.
if (@(Get-KeepAlive).Count -eq 0) {
    Start-Process wsl.exe -ArgumentList "-d $Distro -u root -- sleep infinity" -WindowStyle Hidden
}

# 1. Engine only; keep the chat UI off until the model works.
Invoke-Compose stop webui | Out-Null
if ((Invoke-Compose up -d llama) -ne 0) { Write-Fail 'Could not start the AI engine.'; exit 1 }

$deadline = (Get-Date).AddMinutes(2)
$engineUp = $false
while ((Get-Date) -lt $deadline) {
    try { Invoke-WebRequest -Uri "$ApiUrl/models" -UseBasicParsing -TimeoutSec 5 | Out-Null; $engineUp = $true; break }
    catch { Start-Sleep -Seconds 2 }
}
if (-not $engineUp) { Write-Fail "The AI engine did not start. Check the Logs option."; exit 1 }

# 2. Load the model and ask it a test question (blocks until it answers).
Write-Host "  Loading $model into memory and testing it (can take a minute)..."
$body = @{ model = $model; max_tokens = 5; messages = @(@{ role = 'user'; content = 'Reply with OK' }) } | ConvertTo-Json -Depth 5
try {
    Invoke-RestMethod -Uri "$ApiUrl/v1/chat/completions" -Method Post -ContentType 'application/json' -Body $body -TimeoutSec 900 | Out-Null
} catch {
    Write-Fail "The model did not answer: $($_.Exception.Message)"
    Write-Fail "Check the Logs option (often: not enough memory for this model - run Setup and pick a smaller one)."
    exit 1
}
Write-Ok "$model answered the test question"

# 3. Now the chat UI.
if ((Invoke-Compose up -d webui) -ne 0) { Write-Fail 'Could not start the chat UI.'; exit 1 }
Write-Host '  Waiting for the chat UI' -NoNewline
$deadline = (Get-Date).AddMinutes(10)
$up = $false
while ((Get-Date) -lt $deadline) {
    try { Invoke-WebRequest -Uri $WebUiUrl -UseBasicParsing -TimeoutSec 5 | Out-Null; $up = $true; break }
    catch { Write-Host '.' -NoNewline; Start-Sleep -Seconds 5 }
}
Write-Host ''
if (-not $up) { Write-Fail "The chat UI did not respond. Check the Logs option."; exit 1 }
Write-Ok "Local AI is ready at $WebUiUrl"
if (-not $NoBrowser) { Start-Process $WebUiUrl }
exit 0
