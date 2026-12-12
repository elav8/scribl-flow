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
Add-Type -AssemblyName WindowsBase
Add-Type -AssemblyName UIAutomationTypes
Add-Type -AssemblyName UIAutomationClient
Add-Type -ReferencedAssemblies 'System.Windows.Forms','System.Drawing' -TypeDefinition @'
using System;
using System.Windows.Forms;
using System.Runtime.InteropServices;
public sealed class DraftEditor : RichTextBox {
  public int Pastes = 0;
  public int Returns = 0;
  protected override void WndProc(ref Message message) {
    if (message.Msg == 0x302) Pastes++;
    if (message.Msg == 0x100 && message.WParam.ToInt32() == 13) Returns++;
    base.WndProc(ref message);
  }
}
public static class DesktopCheck {
  [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr hwnd);
  [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr hwnd, out uint pid);
  [DllImport("user32.dll")] public static extern void keybd_event(byte key, byte scan, uint flags, UIntPtr extra);
  [DllImport("user32.dll")] public static extern void mouse_event(uint flags, int x, int y, int data, UIntPtr extra);
  [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] public static extern uint GetClipboardSequenceNumber();
  [DllImport("user32.dll")] public static extern bool OpenClipboard(IntPtr hwnd);
  [DllImport("user32.dll")] public static extern bool CloseClipboard();
  [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr hwnd);
  [DllImport("user32.dll")] public static extern bool RegisterHotKey(IntPtr hwnd, int id, uint mods, uint key);
  [DllImport("user32.dll")] public static extern bool UnregisterHotKey(IntPtr hwnd, int id);
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr hwnd, uint message, IntPtr w, IntPtr l);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern int GetClassName(IntPtr window, System.Text.StringBuilder name, int max);
  [DllImport("user32.dll")] static extern int GetWindowLong(IntPtr window, int field);
  public static string DescribeDraft(IntPtr window) {
    var name = new System.Text.StringBuilder(256);
    GetClassName(window,name,name.Capacity);
    return name.ToString() + " flags " + GetWindowLong(window,-16).ToString("X");
  }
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

function Find-StartupSwitch {
  if ((Get-ActiveProcess) -ne $app.Id) { throw 'Lost the preferences window' }
  $root = [Windows.Automation.AutomationElement]::FromHandle([DesktopCheck]::GetForegroundWindow())
  $named = [Windows.Automation.PropertyCondition]::new(
    [Windows.Automation.AutomationElement]::NameProperty, 'Start with Windows')
  $controls = $root.FindAll([Windows.Automation.TreeScope]::Descendants, $named)
  foreach ($control in $controls) {
    $toggle = $null
    if ($control.TryGetCurrentPattern([Windows.Automation.TogglePattern]::Pattern, [ref]$toggle)) {
      $box = $control.Current.BoundingRectangle
      if ($box.Width -le 0 -or $box.Height -le 0) { continue }
      return @{
        Checked = $toggle.Current.ToggleState -eq [Windows.Automation.ToggleState]::On
        X = [int]($box.X + $box.Width/2)
        Y = [int]($box.Y + $box.Height/2)
      }
    }
  }
}

function Test-StartupSwitch([bool]$enabled) {
  # The window can acquire foreground before WebView2 paints preferences.
  # Locate the actual control and verify its restored state before clicking.
  Wait-Desktop 'settings switch ready' { $null -ne (Find-StartupSwitch) } 15000
  $switch = Find-StartupSwitch
  Write-Host "Startup switch before click checked=$($switch.Checked), point $($switch.X) x $($switch.Y)"
  if ($switch.Checked -eq $enabled) { throw 'Incorrect restored startup switch state' }
  Move-Pointer $switch.X $switch.Y
  Pump-Desktop 80
  Set-Button $true
  Pump-Desktop 40
  Set-Button $false
  $prefs = Join-Path $env:APPDATA 'com.elav8.scribl-flow\marker.json'
  # Observe only this installation's value on the disposable test user.
  $userRun = 'HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\Run'
  $systemRun = 'HKEY_LOCAL_MACHINE\Software\Microsoft\Windows\CurrentVersion\Run'
  try {
    Wait-Desktop "start with Windows $enabled" {
      $entry = [Microsoft.Win32.Registry]::GetValue($userRun, 'scribl-flow', $null)
      $configured = $null -ne $entry -and $entry -ieq ('"' + $exe + '"')
      (Test-Path $prefs) -and (Get-Content -Raw $prefs | ConvertFrom-Json).login -eq $enabled -and
        $configured -eq $enabled -and ($enabled -or $null -eq $entry)
    }
  } finally {
    $user = $null -ne [Microsoft.Win32.Registry]::GetValue($userRun, 'scribl-flow', $null)
    $system = $null -ne [Microsoft.Win32.Registry]::GetValue($systemRun, 'scribl-flow', $null)
    $saved = if (Test-Path $prefs) { (Get-Content -Raw $prefs | ConvertFrom-Json).login } else { 'missing' }
    Write-Host "Startup state user=$user system=$system saved=$saved"
    if ($system) { throw 'Start with Windows escaped the current user account' }
  }
}

function Find-DrawButton {
  if ((Get-ActiveProcess) -ne $app.Id) { return }
  $root = [Windows.Automation.AutomationElement]::FromHandle([DesktopCheck]::GetForegroundWindow())
  $named = [Windows.Automation.PropertyCondition]::new(
    [Windows.Automation.AutomationElement]::NameProperty, 'Draw Mode')
  foreach ($entry in $root.FindAll([Windows.Automation.TreeScope]::Descendants, $named)) {
    $box = $entry.Current.BoundingRectangle
    if ($entry.Current.ControlType -eq [Windows.Automation.ControlType]::Button -and
        $box.Width -gt 0 -and $box.Height -gt 0) {
      return @{X = [int]($box.X + $box.Width/2); Y = [int]($box.Y + $box.Height/2)}
    }
  }
}

function Test-SettingsCapture([IntPtr]$overlay) {
  # An OS close arriving just after a hide must not destroy the reusable window.
  [uint32]$owner = 0
  [void][DesktopCheck]::GetWindowThreadProcessId($overlay, [ref]$owner)
  if ($owner -ne $app.Id -or [DesktopCheck]::IsWindowVisible($overlay) -or
      -not [DesktopCheck]::PostMessage($overlay, 0x0010, [IntPtr]::Zero, [IntPtr]::Zero)) {
    throw 'Expected the installed app to own a hidden overlay'
  }
  [Windows.Forms.Clipboard]::SetText('open from settings')
  Move-Pointer $cx ($cy + 60)
  # A second instance routes to the menu bar/tray settings window.
  $settings = Start-Process -FilePath $exe -PassThru
  Wait-Desktop 'settings Draw Mode button' { $null -ne (Find-DrawButton) } 15000
  $button = Find-DrawButton
  Move-Pointer $button.X $button.Y
  Pump-Desktop 120
  Set-Button $true
  Pump-Desktop 45
  Set-Button $false
  Wait-Desktop 'same overlay after delayed close' { [DesktopCheck]::GetForegroundWindow() -eq $overlay }
  # This crop crosses the exact row that was just covered by settings. Check
  # the underlying blue card, not the white popover, at its top-left corner.
  Draw-Line $button.Y $true
  Send-ChordTap
  Test-Crop $false $false
  Wait-Desktop 'popover sketch finished' { -not [DesktopCheck]::IsWindowVisible($overlay) }
  if (-not $settings.WaitForExit(3000)) { throw 'Settings invocation did not exit' }
  Write-Host 'The overlay survived WM_CLOSE and the settings panel stayed out of the crop.'
}

function Test-Interruption([string]$name, [uint32]$message, [int]$reason) {
  [Windows.Forms.Clipboard]::SetText($name)
  Send-ChordTap
  Wait-Desktop "$name activation" { (Get-ActiveProcess) -eq $app.Id }
  Draw-Line $cy $true
  $overlay = [DesktopCheck]::GetForegroundWindow()
  if ((Get-ActiveProcess) -ne $app.Id -or
      -not [DesktopCheck]::PostMessage($overlay, $message, [IntPtr]$reason, [IntPtr]::Zero)) {
    throw "No overlay for $name"
  }
  Wait-Desktop "$name cancellation" { (Get-ActiveProcess) -ne $app.Id }
  if ([Windows.Forms.Clipboard]::GetText() -ne $name) { throw "$name unexpectedly copied" }
  $form.Activate()
  [void][DesktopCheck]::SetForegroundWindow($form.Handle)
}

function Test-WebDraft([string]$name, [string]$binary, [string[]]$arguments) {
  $client = Start-Process -FilePath $binary -ArgumentList $arguments -PassThru
  try {
    Wait-Desktop "$name local draft" {
      $client.Refresh()
      $client.MainWindowTitle -like 'Ridge first-0-0-0*'
    } 20000
    [void][DesktopCheck]::SetForegroundWindow($client.MainWindowHandle)
    Wait-Desktop "$name focus" { (Get-ActiveProcess) -eq $client.Id }
    Pump-Desktop 500
    foreach ($target in @('first','second')) {
      [Windows.Forms.Clipboard]::SetText($target)
      Send-ChordTap
      Wait-Desktop "$name $target activation" { (Get-ActiveProcess) -eq $app.Id }
      Pump-Desktop 220
      Send-KeyTap 66
      Pump-Desktop 100
      Draw-Line $cy $true
      Send-ChordTap
      Wait-Desktop "$name $target restored" { (Get-ActiveProcess) -eq $client.Id }
      Pump-Desktop 600
      Test-Crop $true $false
      $client.Refresh()
      Write-Host "$name after $target $($client.MainWindowTitle)"
      # The fixture switches drafts on the second restore. Neither a
      # second paste nor any Return may reach it.
      if ($client.MainWindowTitle -notlike "Ridge $target-1-1-0*") { throw "$name delivery mismatch" }
    }
  } finally {
    if (-not $client.HasExited) {
      [void]$client.CloseMainWindow()
      if (-not $client.WaitForExit(3000)) { $client.Kill() }
    }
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
$draft = [DraftEditor]::new()
$draft.SetBounds(35, 65, 290, 110)
$form.Controls.Add($draft)
$other = [DraftEditor]::new()
$other.SetBounds(350, 65, 290, 110)
$form.Controls.Add($other)
$form.Show()
$form.Activate()
Move-Pointer $cx $cy
$app = $null
$log = Join-Path $env:RUNNER_TEMP 'scribl-diagnostics.txt'
$env:SCRIBL_TIMINGS = '1'
try {
  Write-Host "Native STA $([Threading.Thread]::CurrentThread.ApartmentState)"
  $startupFailure = $null
  # A busy default must surface the settings window and leave the owner's binding intact.
  if (-not [DesktopCheck]::RegisterHotKey($form.Handle, 8080, 6, 32)) {
    throw 'Could not reserve the default chord for the collision test'
  }
  try {
    $app = Start-Process -FilePath $exe -PassThru
    Wait-Desktop 'settings on busy shortcut' { (Get-ActiveProcess) -eq $app.Id } 12000
    if ($app.HasExited) { throw 'Shortcut conflict killed the app' }
    Test-StartupSwitch $true
    $app.Kill()
    $app.WaitForExit()
    Move-Pointer $cx $cy
    $app = Start-Process -FilePath $exe -PassThru
    Wait-Desktop 'settings on restart' { (Get-ActiveProcess) -eq $app.Id } 12000
    Test-StartupSwitch $false
    # Leave a real per-user entry for NSIS to remove during uninstall.
    Test-StartupSwitch $true
  } catch {
    $startupFailure = $_.Exception.Message
    Write-Host "Startup check failed: $startupFailure"
  } finally {
    Move-Pointer $cx $cy
    if ($null -ne $app -and -not $app.HasExited) { $app.Kill(); $app.WaitForExit() }
    if (-not [DesktopCheck]::UnregisterHotKey($form.Handle, 8080)) { throw 'Original binding was lost' }
  }
  $app = Start-Process -FilePath $exe -PassThru -RedirectStandardError $log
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
  Write-Host "Test draft $([DesktopCheck]::DescribeDraft($draft.Handle)), has focus $($draft.Focused)"
  if (-not $draft.Focused) { throw 'The Rich Edit test control is not focused' }
  [Windows.Forms.Clipboard]::SetText('initial')
  $cpu = $app.TotalProcessorTime
  Pump-Desktop 1250
  $app.Refresh()
  Write-Host "Idle main process CPU ms over 1250 ms $([math]::Round(($app.TotalProcessorTime - $cpu).TotalMilliseconds,2)), RSS $($app.WorkingSet64)"

  Start-Chord
  # Service the Rich Edit's synchronous window messages immediately.
  Pump-Desktop 20
  Wait-Desktop 'first press opened Draw Mode' { (Get-ActiveProcess) -eq $app.Id }
  Draw-Line ($cy - 25) $true
  Draw-Line ($cy + 25) $false
  Stop-Chord
  # Even a long first press with visible ink must stay in Draw Mode.
  Pump-Desktop 380
  if ((Get-ActiveProcess) -ne $app.Id -or [Windows.Forms.Clipboard]::GetText() -ne 'initial') {
    throw 'Releasing a held shortcut closed Draw Mode or changed the clipboard'
  }
  Write-Host 'Releasing a long first press left the overlay and clipboard intact.'
  Send-ChordTap
  Wait-Desktop 'second press copied an active drag' { [Windows.Forms.Clipboard]::ContainsImage() }
  Set-Button $false
  Wait-Desktop 'restored draft focus' { [DesktopCheck]::GetForegroundWindow() -eq $form.Handle }
  Pump-Desktop 480
  Test-Crop $false $true
  $inserted = $draft.Rtf.Contains('pict') -or $draft.Rtf.Contains('objdata')
  $pastes = $draft.Pastes
  Write-Host "Native image inserted $inserted, paste events $pastes, Returns $($draft.Returns), focus $($draft.Focused)"
  if ($draft.Returns -ne 0 -or $draft.Text.Contains([Environment]::NewLine)) { throw 'Unexpected submission' }

  [void]$form.Focus()
  [Windows.Forms.Clipboard]::SetText('cancel')
  Send-ChordTap
  Wait-Desktop 'tap activation' { (Get-ActiveProcess) -eq $app.Id }
  Pump-Desktop 260
  Draw-Line $cy $true
  Send-KeyTap 27
  Wait-Desktop 'Escape closed overlay' { (Get-ActiveProcess) -ne $app.Id }
  if ([Windows.Forms.Clipboard]::GetText() -ne 'cancel') { throw 'Cancel changed the clipboard' }

  Start-Chord
  Pump-Desktop 45
  Set-Key 32 $false
  Pump-Desktop 255
  Set-Key 16 $false
  Set-Key 17 $false
  Wait-Desktop 'second draw activation' { (Get-ActiveProcess) -eq $app.Id }
  Pump-Desktop 260
  Send-KeyTap 66
  Pump-Desktop 90
  Draw-Line $cy $true
  Send-ChordTap
  Pump-Desktop 400
  Test-Crop $true $false
  Wait-Desktop 'second tap closed overlay' { (Get-ActiveProcess) -ne $app.Id }
  Write-Host "Draft events after tap $($draft.Pastes), focus $($draft.Focused), other $($other.Pastes)"
  if (-not $inserted -or $pastes -ne 1) { throw 'First drawing did not paste an image exactly once' }
  if ($draft.Pastes -ne 2 -or $other.Pastes -ne 0) { throw 'Wrong delivery count after second tap' }

  [Windows.Forms.Clipboard]::SetText('changed draft')
  Send-ChordTap
  Wait-Desktop 'switch test activation' { (Get-ActiveProcess) -eq $app.Id }
  Draw-Line $cy $true
  # Change the focused control on restore, before the app can deliver.
  $form.Add_Activated({ [void]$other.Focus() })
  Send-ChordTap
  Wait-Desktop 'draft switch copy' { [Windows.Forms.Clipboard]::ContainsImage() }
  Pump-Desktop 420
  Write-Host "Switched draft focused $($other.Focused), initial $($draft.Pastes), other $($other.Pastes)"
  if (-not $other.Focused -or $draft.Pastes -ne 2 -or $other.Pastes -ne 0) { throw 'Paste crossed drafts' }
  Test-Crop $false $false

  [Windows.Forms.Clipboard]::SetText('before replacement')
  Send-ChordTap
  Wait-Desktop 'clipboard replacement activation' { (Get-ActiveProcess) -eq $app.Id }
  Draw-Line $cy $true
  Start-Chord
  Wait-Desktop 'copy while held' { [Windows.Forms.Clipboard]::ContainsImage() }
  [Windows.Forms.Clipboard]::SetText('newer clipboard')
  Stop-Chord
  Pump-Desktop 420
  if ($other.Pastes -ne 0 -or [Windows.Forms.Clipboard]::GetText() -ne 'newer clipboard') {
    throw 'Stale clipboard was delivered'
  }
  # Keep ownership in this disposable test process during the first export.
  # A retry must copy the existing stroke exactly once. Holding the modifiers
  # past the delivery window must then leave the result on the clipboard.
  [Windows.Forms.Clipboard]::SetText('busy clipboard')
  Send-ChordTap
  Wait-Desktop 'retry test activation' { (Get-ActiveProcess) -eq $app.Id }
  Draw-Line $cy $true
  if (-not [DesktopCheck]::OpenClipboard($form.Handle)) { throw 'Failed to hold test clipboard' }
  try {
    Send-ChordTap
    Pump-Desktop 750
    if ((Get-ActiveProcess) -ne $app.Id) { throw 'Clipboard error discarded the drawing' }
  } finally {
    if (-not [DesktopCheck]::CloseClipboard()) { throw 'Failed to release test clipboard' }
  }
  if ([Windows.Forms.Clipboard]::GetText() -ne 'busy clipboard') { throw 'Failure replaced clipboard' }
  Start-Chord
  Wait-Desktop 'retry wrote the original sketch' { [Windows.Forms.Clipboard]::ContainsImage() }
  Wait-Desktop 'focus returned for deadline check' { $other.Focused -and (Get-ActiveProcess) -ne $app.Id }
  Pump-Desktop 430
  Stop-Chord
  Pump-Desktop 380
  if ($draft.Pastes -ne 2 -or $other.Pastes -ne 0) { throw 'Late paste after the deadline' }
  Test-Crop $false $false
  Write-Host 'Busy clipboard recovery and late paste suppression passed.'

  [Windows.Forms.Clipboard]::SetText('focus changed')
  Send-ChordTap
  Wait-Desktop 'focus loss activation' { (Get-ActiveProcess) -eq $app.Id }
  Draw-Line $cy $true
  $overlay = [DesktopCheck]::GetForegroundWindow()
  $form.Activate()
  [void][DesktopCheck]::SetForegroundWindow($form.Handle)
  Wait-Desktop 'focus loss hid overlay' {
    [DesktopCheck]::GetForegroundWindow() -eq $form.Handle -and -not [DesktopCheck]::IsWindowVisible($overlay)
  }
  if ([Windows.Forms.Clipboard]::GetText() -ne 'focus changed') { throw 'Losing focus copied a drawing' }

  # Deliver only to our own window. Neither test changes the actual display or power state.
  Test-Interruption 'suspend' 0x0218 4
  Test-Interruption 'display change' 0x007e 32
  Test-SettingsCapture $overlay
  Write-Host 'Native Windows drawing tests passed.'

  $chrome = node -p "require('@playwright/test').chromium.executablePath()"
  $page = [Uri]::new((Join-Path $PSScriptRoot 'draft.html')).AbsoluteUri
  $profile = Join-Path $env:RUNNER_TEMP 'scribl-chromium'
  $browsersFailed = @()
  try {
    Test-WebDraft 'Chromium' $chrome @('--no-first-run','--no-default-browser-check','--disable-background-networking',
      '--force-renderer-accessibility=complete',('--user-data-dir="' + $profile + '"'),('--app=' + $page + '?native=1'))
  } catch { Write-Host "Chromium $($_.Exception.Message)"; $browsersFailed += 'Chromium' }
  try {
    Test-WebDraft 'Electron' (Join-Path $env:RUNNER_TEMP 'electron\electron.exe') @(('"' + (Join-Path $PSScriptRoot 'electron.cjs') + '"'))
  } catch { Write-Host "Electron $($_.Exception.Message)"; $browsersFailed += 'Electron' }
  if ($browsersFailed.Count) { throw "Web draft failures on $($browsersFailed -join ', ')" }
  if ($null -ne $startupFailure) { throw "Startup check failed: $startupFailure" }
} finally {
  Set-Button $false
  Stop-Chord
  $form.Close()
  $form.Dispose()
  if ($null -ne $app -and -not $app.HasExited) { $app.Kill(); $app.WaitForExit() }
  if (Test-Path $log) { Get-Content $log | Where-Object { $_ -match '^scribl-flow ' } | ForEach-Object { Write-Host $_ } }
  $uninstaller = Join-Path $folder 'uninstall.exe'
  if (Test-Path $uninstaller) {
    $remove = Start-Process -FilePath $uninstaller -ArgumentList '/S' -Wait -PassThru
    if ($remove.ExitCode -ne 0) { throw 'Uninstall failed' }
    Wait-Desktop 'uninstalled' { -not (Test-Path $exe) }
    $runKey = 'HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\Run'
    Wait-Desktop 'startup entry removed' {
      $null -eq [Microsoft.Win32.Registry]::GetValue($runKey, 'scribl-flow', $null)
    }
  } else { throw 'Missing uninstaller' }
}
