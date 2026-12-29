# Starts the EXE on real Windows and reports whether a window appears.
param([Parameter(Mandatory)][string]$Exe, [string]$Out = 'smoke', [int]$Seconds = 10)
New-Item -ItemType Directory -Force $Out | Out-Null
$data = Join-Path $env:APPDATA 'IPChanger'
$from = Get-Date
$p = Start-Process -FilePath (Resolve-Path $Exe) -PassThru
$null = $p.Handle
Start-Sleep -Seconds $Seconds
$p.Refresh()
if ($p.HasExited) { 'EXITED code=0x{0:X8}' -f $p.ExitCode }
else { "RUNNING title='$($p.MainWindowTitle)' hwnd=$($p.MainWindowHandle) responding=$($p.Responding) cpu=$($p.CPU) ws=$([int]($p.WorkingSet64/1MB))MB" }

Add-Type -AssemblyName System.Windows.Forms, System.Drawing
$b = [Windows.Forms.SystemInformation]::VirtualScreen
$bmp = New-Object Drawing.Bitmap $b.Width, $b.Height
try {
    [Drawing.Graphics]::FromImage($bmp).CopyFromScreen($b.Location, [Drawing.Point]::Empty, $b.Size)
    $bmp.Save((Join-Path (Resolve-Path $Out) 'screen.png'))
} catch { "screenshot failed: $_" }

Get-ChildItem $data -ErrorAction SilentlyContinue | ForEach-Object { "$($_.Name) $($_.Length)" }
foreach ($log in 'startup.log', 'error.log', 'timing.log') {
    $f = Join-Path $data $log
    if (Test-Path $f) { "--- $log"; Get-Content $f -Encoding UTF8 }
}
'--- event log'
Get-WinEvent -FilterHashtable @{ LogName = 'Application'; StartTime = $from } -ErrorAction SilentlyContinue |
    Where-Object { $_.ProviderName -match 'Application Error|SideBySide|Windows Error|Application Hang' } |
    ForEach-Object { "$($_.ProviderName): $($_.Message)" }
$ok = -not $p.HasExited -and $p.MainWindowHandle -ne 0
if (-not $p.HasExited) { $p.Kill() }
if (-not $ok) { exit 1 }
