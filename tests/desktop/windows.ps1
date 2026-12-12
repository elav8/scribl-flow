# Run only on a disposable, interactive GitHub runner. Exercises the actual installer.
[CmdletBinding()]
param([Parameter(Mandatory)][string]$Bundle)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
if ($env:GITHUB_ACTIONS -ne 'true' -or $env:RUNNER_OS -ne 'Windows') {
  throw 'This test moves the pointer and replaces the clipboard. Use a Windows Actions runner.'
}

Add-Type -AssemblyName System.Windows.Forms
Add-Type -AssemblyName System.Drawing
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class DesktopCheck {
  [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr hwnd);
  [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr hwnd, out uint pid);
  [DllImport("user32.dll")] public static extern void keybd_event(byte key, byte scan, uint flags, UIntPtr extra);
  [DllImport("user32.dll")] public static extern void mouse_event(uint flags, int x, int y, int data, UIntPtr extra);
  [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] public static extern uint GetClipboardSequenceNumber();
  [DllImport("user32.dll")] public static extern bool RegisterHotKey(IntPtr hwnd, int id, uint mods, uint key);
  [DllImport("user32.dll")] public static extern bool UnregisterHotKey(IntPtr hwnd, int id);
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
}
'@

function Pump-Desktop([int]$milliseconds) {
  $timer = [Diagnostics.Stopwatch]::StartNew()
  do {
    [Windows.Forms.Application]::DoEvents()
    Start-Sleep -Milliseconds 5
  } while ($timer.ElapsedMilliseconds -lt $milliseconds)
}
function Wait-Desktop([string]$phase, [scriptblock]$predicate, [int]$timeout = 6000) {
  $timer = [Diagnostics.Stopwatch]::StartNew()
  while (-not (& $predicate)) {
    if ($timer.ElapsedMilliseconds -gt $timeout) { throw "Timed out waiting for $phase" }
    Pump-Desktop 6
  }
  Write-Host "$phase after $($timer.ElapsedMilliseconds) ms"
}
function Get-ActiveProcess {
  [uint32]$owner = 0
  [void][DesktopCheck]::GetWindowThreadProcessId([DesktopCheck]::GetForegroundWindow(), [ref]$owner)
  return $owner
}
function Set-Key([byte]$key, [bool]$down) {
  $flags = if ($down) { 0 } else { 2 }
  [DesktopCheck]::keybd_event($key, 0, $flags, [UIntPtr]::Zero)
}
function Send-KeyTap([byte]$key) { Set-Key $key $true; Set-Key $key $false }
function Start-Chord {
  Set-Key 17 $true
  Set-Key 16 $true
  Set-Key 32 $true
}
function Stop-Chord {
  Set-Key 32 $false
  Set-Key 16 $false
  Set-Key 17 $false
}
function Send-ChordTap { Start-Chord; Pump-Desktop 36; Stop-Chord }
function Set-Button([bool]$down) {
  $flag = if ($down) { 2 } else { 4 }
  [DesktopCheck]::mouse_event($flag, 0, 0, 0, [UIntPtr]::Zero)
}
function Move-Pointer([int]$x, [int]$y) {
  if (-not [DesktopCheck]::SetCursorPos($x, $y)) { throw 'No interactive cursor' }
}
function Draw-Line([int]$y, [bool]$release) {
  Move-Pointer ($cx - 85) $y
  Pump-Desktop 30
  Set-Button $true
  for ($i = -80; $i -le 85; $i += 5) {
    Move-Pointer ($cx + $i) $y
    Pump-Desktop 6
  }
  if ($release) { Set-Button $false }
}
function Test-Crop([bool]$blank, [bool]$twoStrokes) {
  Wait-Desktop 'clipboard image' { [Windows.Forms.Clipboard]::ContainsImage() }
  $formats = [Windows.Forms.Clipboard]::GetDataObject().GetFormats()
  Write-Host "Clipboard formats $($formats -join ', ')"
  $image = [Windows.Forms.Clipboard]::GetImage()
  if ($null -eq $image) { throw 'No bitmap available' }
  $bitmap = [Drawing.Bitmap]::new($image)
  try {
    $w = $bitmap.Width; $h = $bitmap.Height
    $pixel = $bitmap.GetPixel(3, 3)
    Write-Host "Clipboard crop $w x $h, corner $pixel"
    if ($w -lt 180 -or $w -gt 420 -or $h -gt 280) { throw 'Unexpected crop size' }
    if ($blank) {
      if ($pixel.R -ne 255 -or $pixel.G -ne 255 -or $pixel.B -ne 255) { throw 'Screen leaked into blank output' }
    } elseif ([math]::Abs($pixel.R - 36) -gt 5 -or [math]::Abs($pixel.G - 94) -gt 5 -or [math]::Abs($pixel.B - 130) -gt 5) {
      throw 'Missing underlying screen pixels'
    }
    $rows = 0; $inLine = $false; $rightmost = 0
    for ($y = 0; $y -lt $h; $y++) {
      $red = $false
      for ($x = 0; $x -lt $w; $x++) {
        $p = $bitmap.GetPixel($x, $y)
        if ($p.R -gt 205 -and $p.G -lt 110 -and $p.B -lt 85) {
          $red = $true; $rightmost = [math]::Max($rightmost, $x)
        }
      }
      if ($red -and -not $inLine) { $rows++ }
      $inLine = $red
    }
    $want = if ($twoStrokes) { 2 } else { 1 }
    if ($rows -ne $want -or $rightmost -lt 185) { throw "Incorrect marker output ($rows strokes, tip $rightmost)" }
    if (-not [Windows.Forms.Clipboard]::GetDataObject().GetDataPresent('PNG')) { throw 'PNG flavor is missing' }
  } finally {
    $bitmap.Dispose()
    $image.Dispose()
  }
}

[void][DesktopCheck]::SetProcessDPIAware()
$installer = Get-ChildItem (Join-Path $Bundle 'nsis') -Filter '*.exe' | Select-Object -First 1
$install = Start-Process -FilePath $installer.FullName -ArgumentList '/S' -Wait -PassThru
if ($install.ExitCode -ne 0) { throw "NSIS installation failed with $($install.ExitCode)" }
$folder = Join-Path $env:LOCALAPPDATA 'scribl-flow'
$exe = Join-Path $folder 'scribl-flow.exe'
$original = Join-Path (Split-Path $Bundle -Parent) 'scribl-flow.exe'
if ((Get-FileHash $exe).Hash -ne (Get-FileHash $original).Hash) { throw 'Installed executable differs from the packaged build' }

$screen = [Windows.Forms.Screen]::PrimaryScreen.Bounds
$cx = [int]($screen.Width / 2); $cy = [int]($screen.Height / 2)
Write-Host "Desktop $($screen.Width) x $($screen.Height), interactive $([Environment]::UserInteractive)"
$form = [Windows.Forms.Form]::new()
$form.Text = 'Local test card'
$form.FormBorderStyle = 'None'
$form.StartPosition = 'Manual'
$form.Bounds = $screen
$form.BackColor = [Drawing.Color]::FromArgb(36,94,130)
$draft = [Windows.Forms.RichTextBox]::new()
$draft.SetBounds(35, 65, 290, 110)
$form.Controls.Add($draft)
$form.Show()
$form.Activate()
Move-Pointer $cx $cy
$app = $null
try {
  Write-Host "Native STA $([Threading.Thread]::CurrentThread.ApartmentState)"
  $app = Start-Process -FilePath $exe -PassThru
  Pump-Desktop 3500
  if ($app.HasExited) { throw 'The tray process exited early' }
  $form.Activate()
  [void][DesktopCheck]::SetForegroundWindow($form.Handle)
  [void]$draft.Focus()
  Wait-Desktop 'local draft focus' { [DesktopCheck]::GetForegroundWindow() -eq $form.Handle }
  if ([DesktopCheck]::RegisterHotKey([IntPtr]::Zero, 8080, 6, 32)) {
    [void][DesktopCheck]::UnregisterHotKey([IntPtr]::Zero, 8080)
    throw 'The global shortcut is not registered'
  }
  [Windows.Forms.Clipboard]::SetText('initial')
  $cpu = $app.TotalProcessorTime
  Pump-Desktop 1250
  $app.Refresh()
  Write-Host "Idle main process CPU ms over 1250 ms $([math]::Round(($app.TotalProcessorTime - $cpu).TotalMilliseconds,2)), RSS $($app.WorkingSet64)"

  Start-Chord
  Wait-Desktop 'hold activation' { (Get-ActiveProcess) -eq $app.Id }
  Pump-Desktop 360
  Draw-Line ($cy - 25) $true
  Draw-Line ($cy + 25) $false
  Stop-Chord
  Wait-Desktop 'hold release copied image' { [Windows.Forms.Clipboard]::ContainsImage() }
  Set-Button $false
  Test-Crop $false $true
  Wait-Desktop 'restored draft focus' { [DesktopCheck]::GetForegroundWindow() -eq $form.Handle }
  Pump-Desktop 350
  Write-Host "Native image inserted $($draft.Rtf.Contains('pict'))"
  if ($draft.Text.Contains([Environment]::NewLine)) { throw 'Unexpected submission' }

  [void]$form.Focus()
  [Windows.Forms.Clipboard]::SetText('cancel')
  Send-ChordTap
  Wait-Desktop 'tap activation' { (Get-ActiveProcess) -eq $app.Id }
  Pump-Desktop 260
  Draw-Line $cy $true
  Send-KeyTap 27
  Wait-Desktop 'Escape closed overlay' { (Get-ActiveProcess) -ne $app.Id }
  if ([Windows.Forms.Clipboard]::GetText() -ne 'cancel') { throw 'Cancel changed the clipboard' }

  Send-ChordTap
  Wait-Desktop 'second draw activation' { (Get-ActiveProcess) -eq $app.Id }
  Pump-Desktop 260
  Send-KeyTap 66
  Pump-Desktop 90
  Draw-Line $cy $true
  Send-ChordTap
  Test-Crop $true $false
  Wait-Desktop 'second tap closed overlay' { (Get-ActiveProcess) -ne $app.Id }
  Write-Host 'Native Windows drawing tests passed.'
} finally {
  Set-Button $false
  Stop-Chord
  $form.Close()
  $form.Dispose()
  if ($null -ne $app -and -not $app.HasExited) { $app.Kill(); $app.WaitForExit() }
  $uninstaller = Join-Path $folder 'uninstall.exe'
  if (Test-Path $uninstaller) {
    $remove = Start-Process -FilePath $uninstaller -ArgumentList '/S' -Wait -PassThru
    if ($remove.ExitCode -ne 0) { throw 'Uninstall failed' }
    Wait-Desktop 'uninstalled' { -not (Test-Path $exe) }
  } else { throw 'Missing uninstaller' }
}
