# nubit-hardware-agent installer — Windows (PowerShell)
# Usage:
#   iwr -useb https://raw.githubusercontent.com/nubitio/nubit-hardware-agent/main/install.ps1 | iex

$ErrorActionPreference = "Stop"

$REPO    = "nubitio/nubit-hardware-agent"
$BINARY  = "nubit-hardware-agent.exe"
# Names earlier releases shipped under, newest first: stopped and migrated on upgrade.
$LEGACY_NAMES = @("efact-hardware-agent", "efact-printer-agent")
$ASSET   = "nubit-hardware-agent-windows-x86_64.zip"

$INSTALL_DIR = "$env:LOCALAPPDATA\nubit-hardware-agent"
$CONFIG_DIR  = "$env:APPDATA\nubit-hardware-agent"

function Write-Info  { Write-Host "[nubit-hardware-agent] $args" -ForegroundColor Cyan }
function Write-Ok    { Write-Host "[nubit-hardware-agent] $args" -ForegroundColor Green }
function Write-Err   { Write-Host "[nubit-hardware-agent] $args" -ForegroundColor Red; exit 1 }

Write-Info "Fetching latest release..."
# The tag comes from the redirect of the releases page, not from api.github.com: the API
# allows 60 anonymous requests an hour per IP, which a shared connection soon runs out of.
$TAG = $null
try {
    $latest = Invoke-WebRequest -Uri "https://github.com/$REPO/releases/latest" -Method Head -UseBasicParsing
    $final = $latest.BaseResponse.ResponseUri
    if (-not $final) { $final = $latest.BaseResponse.RequestMessage.RequestUri }
    if ("$final" -match '/releases/tag/(.+)$') { $TAG = $Matches[1] }
} catch { }

if ($TAG) {
    Write-Info "Latest release: $TAG"
    $DOWNLOAD_URL = "https://github.com/$REPO/releases/download/$TAG/$ASSET"
} else {
    $TAG = "(latest)"
    $DOWNLOAD_URL = "https://github.com/$REPO/releases/latest/download/$ASSET"
}

$TMP = Join-Path $env:TEMP "nubit-hardware-agent-install"
if (Test-Path $TMP) { Remove-Item $TMP -Recurse -Force }
New-Item -ItemType Directory -Path $TMP | Out-Null

Write-Info "Downloading $ASSET..."
Invoke-WebRequest -Uri $DOWNLOAD_URL -OutFile (Join-Path $TMP $ASSET)
Expand-Archive -Path (Join-Path $TMP $ASSET) -DestinationPath $TMP -Force

Get-Process (@("nubit-hardware-agent") + $LEGACY_NAMES) -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue

New-Item -ItemType Directory -Path $INSTALL_DIR -Force | Out-Null
Copy-Item (Join-Path $TMP $BINARY) (Join-Path $INSTALL_DIR $BINARY) -Force

New-Item -ItemType Directory -Path $CONFIG_DIR -Force | Out-Null

$configFile = Join-Path $CONFIG_DIR "config.toml"
if (-not (Test-Path $configFile)) {
    foreach ($legacy in $LEGACY_NAMES) {
        $legacyFile = Join-Path "$env:APPDATA\$legacy" "config.toml"
        if (Test-Path $legacyFile) {
            Copy-Item $legacyFile $configFile
            Write-Info "Migrated config from $legacyFile"
            break
        }
    }
    if (-not (Test-Path $configFile)) {
        Copy-Item (Join-Path $TMP "config.toml") $configFile
    }
}

$exampleSrc = Join-Path $TMP "config.toml.example"
if (Test-Path $exampleSrc) {
    Copy-Item $exampleSrc (Join-Path $CONFIG_DIR "config.toml.example") -Force
    Write-Ok "Reference config: $(Join-Path $CONFIG_DIR 'config.toml.example')"
}

$TASK_NAME = "nubit-hardware-agent"
$action = New-ScheduledTaskAction -Execute (Join-Path $INSTALL_DIR $BINARY)
$trigger = New-ScheduledTaskTrigger -AtLogOn
$settings = New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -StartWhenAvailable
Register-ScheduledTask -TaskName $TASK_NAME -Action $action -Trigger $trigger -Settings $settings -Force | Out-Null
foreach ($legacy in $LEGACY_NAMES) {
    Unregister-ScheduledTask -TaskName $legacy -Confirm:$false -ErrorAction SilentlyContinue
}
Start-ScheduledTask -TaskName $TASK_NAME

Write-Ok "nubit-hardware-agent $TAG installed successfully."
Write-Ok "Agent running on http://127.0.0.1:8765"
Write-Ok "Panel: tray icon -> Abrir panel"
Write-Ok "Config: $(Join-Path $CONFIG_DIR 'config.toml')"