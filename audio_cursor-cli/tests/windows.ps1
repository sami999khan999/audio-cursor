# Uses the release build as a person would: selects text in Notepad, presses the
# hotkeys, opens the app window. Leaves screenshots in target/windows-test.
#   cargo build --release --all-features; ./tests/windows.ps1
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
$root = Split-Path $PSScriptRoot
$exe = "$root/target/release/audio-cursor.exe"
$app = "$root/target/release/audio-cursor-gui.exe"
$dir = "$root/target/windows-test"
Remove-Item $dir -Recurse -Force -ErrorAction Ignore
New-Item "$dir/out" -ItemType Directory | Out-Null
$env:AUDIO_CURSOR_CONFIG = "$dir/config.toml"
"export_dir = '$dir/out'" | Set-Content $env:AUDIO_CURSOR_CONFIG
$failed = @()

function Check($what, $ok) {
  Write-Host "$(if ($ok) { 'ok    ' } else { 'FAILED' }) $what"
  if (-not $ok) { $script:failed += $what }
}
function Until($seconds, $test) {
  foreach ($i in 1..($seconds * 5)) { if (& $test) { return $true }; Start-Sleep -Milliseconds 200 }
  return $false
}
function Shot($name) {
  $area = [Windows.Forms.SystemInformation]::VirtualScreen
  $image = [Drawing.Bitmap]::new($area.Width, $area.Height)
  [Drawing.Graphics]::FromImage($image).CopyFromScreen($area.Location, [Drawing.Point]::Empty, $area.Size)
  $image.Save("$dir/$name.png")
}
function Press($window, $keys) {
  [void](New-Object -ComObject WScript.Shell).AppActivate($window.Id)
  Start-Sleep -Milliseconds 400
  [Windows.Forms.SendKeys]::SendWait($keys)
}

Start-Process $exe daemon -WindowStyle Hidden
Check 'the background process starts' (Until 10 { (& $exe status) -match '^idle' })

'Every harbour has an hour when nothing moves.' | Set-Content "$dir/note.txt"
$notepad = Start-Process notepad "$dir/note.txt" -PassThru
Start-Sleep 2
Set-Clipboard 'my own clipboard'
Press $notepad '^a'
Press $notepad '^%m'
Check 'Ctrl+Alt+M saves the selection in Notepad as an MP3' (Until 30 { Get-ChildItem "$dir/out/Every harbour*.mp3" | Where-Object Length -gt 5000 })
Check 'the clipboard is put back' ((Get-Clipboard) -eq 'my own clipboard')

# Without a sound card this ends in a message, which a notification shows.
Press $notepad '^%r'
Check 'Ctrl+Alt+R reads the selection' (Until 15 { (& $exe recent) -match 'Every harbour' })
Start-Sleep 1
Shot 'notification'
& $exe stop

$window = Start-Process $app -PassThru
Check 'the app window opens' (Until 20 { $window.Refresh(); $window.MainWindowTitle -eq 'Audio Cursor' })
Start-Sleep 5
Shot 'app'
Check 'the app window stays' (-not $window.HasExited)
$second = Start-Process $app -PassThru
Check 'a second one gives way to the first' ($second.WaitForExit(8000))
Check 'it is in the Start menu' (Until 15 { Test-Path "$env:APPDATA/Microsoft/Windows/Start Menu/Programs/Audio Cursor.lnk" })

$run = 'HKCU:/Software/Microsoft/Windows/CurrentVersion/Run'
& $exe set start_at_login true
Check 'start at login can be turned on' (Until 5 { (Get-ItemProperty $run).'Audio Cursor' -match '--background' })
& $exe set start_at_login false
Check 'and off' (Until 5 { -not (Get-ItemProperty $run).'Audio Cursor' })

& $exe quit
Check 'the background process quits' (Until 5 { -not (Get-Process audio-cursor -ErrorAction Ignore) })
Start-Sleep 1
Shot 'app-without-the-reader'
Stop-Process -Id $window.Id, $notepad.Id -ErrorAction Ignore
if ($failed) { Write-Host "$($failed.Count) failed"; exit 1 }
