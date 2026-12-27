# On a Windows with nothing of ours: installs the last Electron version, updates it to the installer in release/ as the
# updater does, and checks that the program is the new one and that nothing of the streamer's was lost.
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Security, System.Windows.Forms, System.Drawing
New-Item -ItemType Directory -Force shots | Out-Null
$here = "$env:LOCALAPPDATA\Trigglow"
$bad = @()
function Check($what, $ok) { Write-Host "$(if ($ok) { 'ok ' } else { 'NO ' }) $what"; if (-not $ok) { $script:bad += $what } }
function Shot($name) {
  $b = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
  $bmp = New-Object System.Drawing.Bitmap $b.Width, $b.Height
  [System.Drawing.Graphics]::FromImage($bmp).CopyFromScreen(0, 0, 0, 0, $bmp.Size)
  $bmp.Save("$PWD/shots/$name.png")
}

$old = "$env:RUNNER_TEMP\old.exe"
Invoke-WebRequest https://github.com/TrigglowStudios/TrigglowStudio/releases/download/desktop-v1.1.0/Trigglow-1.1.0-win-x64.exe -OutFile $old
Start-Process $old '/S' -Wait
Check 'the old one is installed' (Test-Path "$here\resources\app\dist\main.js")

# The old program itself leaves what a streamer would have: only its script is another one, for a moment.
$main = "$here\resources\app\dist\main.js"
Copy-Item $main "$env:RUNNER_TEMP\main.js"
@'
const { app, session, safeStorage } = require('electron');
const fs = require('node:fs'), path = require('node:path');
app.setAppUserModelId('com.trigglow.desktop');
app.whenReady().then(async () => {
  const cookies = session.defaultSession.cookies;
  await cookies.set({ url: 'https://api.trigglow.com', name: 'trigglow_session', value: encodeURIComponent('tok+/='), path: '/', httpOnly: true, secure: true, sameSite: 'lax', expirationDate: Date.now() / 1000 + 9999 });
  await cookies.flushStore();
  const to = app.getPath('userData');
  fs.mkdirSync(path.join(to, 'studio'), { recursive: true });
  fs.writeFileSync(path.join(to, 'studio/kept.json'), '{}');
  fs.writeFileSync(path.join(to, 'config.json'), JSON.stringify({ onboarded: true, obs: { mode: 'manual', host: '127.0.0.1', port: 4499, password: safeStorage.encryptString('clave').toString('base64'), encrypted: true } }));
  fs.writeFileSync(process.env.SAID, to);
  app.setLoginItemSettings({ openAtLogin: true, args: ['--hidden'] });
  setTimeout(() => app.quit(), 2000);
});
'@ | Set-Content $main
$env:SAID = "$env:RUNNER_TEMP\said.txt"
Start-Process "$here\Trigglow.exe" -Wait
Copy-Item "$env:RUNNER_TEMP\main.js" $main
Write-Host "it kept its things in $(Get-Content $env:SAID)"

function Try-Icon($name) {
  Start-Process "$here\Trigglow.exe"; Start-Sleep 12; Shot $name
  Get-Process Trigglow -ErrorAction SilentlyContinue | Stop-Process -Force; Start-Sleep 3
}
Try-Icon 'icon-old'
Start-Process $old '--updated', '/S' -Wait
Try-Icon 'icon-old-again'

# As the updater runs it, with the old one open.
$running = Start-Process "$here\Trigglow.exe" '--hidden' -PassThru
Start-Sleep 8
$new = Get-Item release/Trigglow-*-win-x64.exe
Write-Host "$($new.Name): $([math]::Round($new.Length / 1MB)) MB"
$took = Measure-Command { Start-Process $new.FullName '--updated', '/S' -Wait }
Write-Host "installed in $([math]::Round($took.TotalSeconds)) s"
$running.Refresh()
Check 'the old one was closed' $running.HasExited
Check 'nothing of Electron is left' (-not (Test-Path "$here\resources\app") -and -not (Test-Path "$here\resources.pak"))
Check 'the engine is there' (Test-Path "$here\engine\bin\64bit\obs.dll")
Check 'it can be uninstalled' (Test-Path "$here\Uninstall Trigglow.exe")
$entries = Get-ItemProperty HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\* | Where-Object DisplayName -like 'Trigglow*'
$entries | Format-List DisplayName, DisplayVersion, InstallLocation, UninstallString
Check 'Windows lists it once' (@($entries).Count -eq 1)
Get-ChildItem "$env:APPDATA\Microsoft\Windows\Start Menu\Programs", "$env:USERPROFILE\Desktop" -Filter Trigglow* | ForEach-Object { Write-Host "shortcut: $($_.FullName)" }

# Without network: the session is made up, and nobody has to be asked about it.
$env:HTTPS_PROXY = $env:HTTP_PROXY = 'http://127.0.0.1:9'
$app = Start-Process "$here\Trigglow.exe" -PassThru -RedirectStandardError shots/updated.log
Start-Sleep 15
Shot 'updated'
Check 'it opens' (-not $app.HasExited)
# The taskbar may remember the icon of when the program wasn't there.
Stop-Process -Name explorer; Start-Sleep 12
Shot 'updated-later'
Get-Content shots/updated.log -Tail 30
$data = "$env:APPDATA\Trigglow Studio"
function Open($sealed) {
  $bytes = [Convert]::FromBase64String($sealed.Substring('dpapi:'.Length))
  [Text.Encoding]::UTF8.GetString([Security.Cryptography.ProtectedData]::Unprotect($bytes, $null, 'CurrentUser'))
}
Check 'the session is the same' ((Test-Path "$data\session") -and (Open (Get-Content "$data\session" -Raw)) -eq 'tok+/=')
$config = Get-Content "$data\config.json" -Raw | ConvertFrom-Json
Check 'the settings are the same' ($config.onboarded -and $config.obs.port -eq 4499)
Check 'their secrets open' ((Open $config.obs.password) -eq 'clave')
Check 'the scenes are there' (Test-Path "$data\studio\kept.json")
$starts = (Get-Item HKCU:\Software\Microsoft\Windows\CurrentVersion\Run).Property | ForEach-Object { "$_ = $((Get-ItemProperty HKCU:\Software\Microsoft\Windows\CurrentVersion\Run).$_)" } | Where-Object { $_ -like '*Trigglow.exe*' }
Write-Host ($starts -join "`n")
Check 'it still opens with Windows, once' (@($starts).Count -eq 1)

Stop-Process $app
Start-Sleep 2
Start-Process $new.FullName '--updated', '/S' -Wait
Try-Icon 'icon-new-again'
Start-Process "$here\Uninstall Trigglow.exe" '/S' -Wait
Start-Sleep 5
Check 'uninstalled, the program is gone' (-not (Test-Path "$here\Trigglow.exe"))
Check 'and not what is theirs' (Test-Path "$data\config.json")
if ($bad) { throw "wrong: $($bad -join ', ')" }
