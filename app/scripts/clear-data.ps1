# Clears user data (chats and/or models) but keeps Local AI installed.
. "$PSScriptRoot\common.ps1"

if (-not (Test-DistroExists)) { Write-Fail 'Local AI is not installed.'; exit 1 }

Write-Host ''
Write-Host '  Clear data (Local AI stays installed)' -ForegroundColor White
Write-Host '   1) Chats and settings   (models are kept)'
Write-Host '   2) Downloaded models    (download one again with Setup)'
Write-Host '   3) Everything above'
Write-Host '   0) Cancel'
$c = Read-Host "`n  Choose"
$chats  = $c -in '1', '3'
$models = $c -in '2', '3'
if (-not ($chats -or $models)) { Write-Host '  Cancelled.'; exit 0 }

$what = @()
if ($chats)  { $what += 'all chats, uploaded files and Open WebUI settings' }
if ($models) { $what += 'all downloaded models' }
Write-Note ('This permanently deletes ' + ($what -join ' and ') + '.')

# Optional backup of the chat database to Documents.
$backup = $null
if ($chats -and (Read-YesNo 'Save a backup of your chats to your Documents folder first?')) {
    $docs   = [Environment]::GetFolderPath('MyDocuments')
    $backup = Join-Path $docs ('local-ai-chats-' + (Get-Date -Format 'yyyy-MM-dd_HHmm') + '.db')
}

if ((Read-Host "  Type 'yes' to continue") -ne 'yes') { Write-Host '  Cancelled.'; exit 0 }

Write-Step 'Stopping Local AI'
Invoke-Compose down | Out-Null

if ($backup) {
    $src = '/var/lib/docker/volumes/local-ai_webui-data/_data/webui.db'
    $dst = (Get-WslPath (Split-Path $backup)) + '/' + (Split-Path $backup -Leaf)
    if ((Invoke-Distro cp $src $dst) -eq 0 -and (Test-Path $backup)) { Write-Ok "Chats backed up to $backup" }
    else { Write-Fail 'Backup failed - nothing was deleted.'; exit 1 }
}

if ($chats) {
    Write-Step 'Deleting chats and settings'
    Invoke-Distro docker volume rm -f local-ai_webui-data | Out-Null
    Write-Ok 'Chats, uploads and settings deleted'
    Write-Note 'Your browser may still remember small UI preferences for localhost:3000 (no chat content).'
}

if ($models) {
    Write-Step 'Deleting models'
    Invoke-Distro docker volume rm -f local-ai_models | Out-Null
    if (Test-Path $ModelsIni) { Remove-Item $ModelsIni -Force }
    $state = Get-State
    if ($state) {
        $state | Add-Member -NotePropertyName setupComplete -NotePropertyValue $false -Force
        Save-State $state
    }
    Write-Ok 'Models deleted'
    Write-Note 'Choose Setup in the menu to download a model again.'
}

$diag = Join-Path $DataDir 'diagnose.txt'
if (Test-Path $diag) { Remove-Item $diag -Force }

Write-Host "`n  Done. Local AI is still installed." -ForegroundColor Green
if (-not $models) { Write-Host '  Choose Start in the menu to use it again with a fresh, empty chat history.' }
exit 0
