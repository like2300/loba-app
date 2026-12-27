# Essaie l'installateur sur une machine Windows neuve : installation, démarrage, mise à jour, retrait.
# Les captures vont dans target\captures.
$ErrorActionPreference = 'Stop'
Set-Location "$PSScriptRoot\..\.."
$installateur = (Get-Item loba_*_windows.exe).FullName
$app = "$env:LOCALAPPDATA\Programs\Loba"
$captures = New-Item -ItemType Directory -Force target\captures
Add-Type -AssemblyName System.Windows.Forms, System.Drawing

function Capturer($nom) {
    $zone = [Windows.Forms.Screen]::PrimaryScreen.Bounds
    $image = [Drawing.Bitmap]::new($zone.Width, $zone.Height)
    [Drawing.Graphics]::FromImage($image).CopyFromScreen(0, 0, 0, 0, $image.Size)
    $image.Save("$captures\$nom.png")
}
function Verifier($condition, $texte) {
    if (-not $condition) { Capturer 'echec'; throw "Échec : $texte" }
    Write-Host "OK : $texte"
}
function Ouvert { @(Get-Process loba -ErrorAction SilentlyContinue | Where-Object MainWindowHandle -ne 0) }

$p = Start-Process $installateur '/VERYSILENT /SUPPRESSMSGBOXES /NORESTART /LOG=target\captures\installation.log' -PassThru -Wait
Verifier ($p.ExitCode -eq 0) 'installation sans droit administrateur'
foreach ($f in 'loba.exe', 'ffmpeg.exe', 'ffprobe.exe', 'licences\loba-LICENSE.txt', 'licences\ffmpeg-LGPL-2.1.txt', 'licences\rust-crates-LICENSES.txt') {
    Verifier (Test-Path "$app\$f") "$f est installé"
}
Verifier (Test-Path "$env:APPDATA\Microsoft\Windows\Start Menu\Programs\Loba.lnk") 'Loba est dans le menu Démarrer'
Start-Process "$app\loba.exe" '--aide' -RedirectStandardOutput target\captures\aide.txt -Wait
Verifier ((Get-Content target\captures\aide.txt -Raw) -match '--creer') "l'aide s'affiche"

# Clics et touches, comme une personne.
Add-Type -Name Souris -Namespace Essai -MemberDefinition @'
[StructLayout(LayoutKind.Sequential)] public struct Point { public int X, Y; }
[DllImport("user32.dll")] public static extern bool ClientToScreen(IntPtr h, ref Point p);
[DllImport("user32.dll")] public static extern bool GetClientRect(IntPtr h, int[] zone);
[DllImport("user32.dll")] public static extern bool MoveWindow(IntPtr h, int x, int y, int l, int t, bool dessine);
[DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
[DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
[DllImport("user32.dll")] public static extern void mouse_event(int action, int x, int y, int d, IntPtr e);
[DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindow(string classe, string titre);
'@
function Touches($texte, $pause = 2) { [Windows.Forms.SendKeys]::SendWait($texte); Start-Sleep $pause }

# Le système seul, sans le FFmpeg des essais, avec une vidéo dans un dossier avec des accents.
$videos = New-Item -ItemType Directory -Force "$env:TEMP\Vidéos d'été"
$video = "$videos\Essai - 01.mp4"
$doublee = "$videos\Déjà doublée - 01.mkv"
Copy-Item docs\sintel-original.mp4 $video
& "$app\ffmpeg.exe" -v error -i $video -map 0:v -map 0:a:0 -c copy -metadata:s:a:0 'title=Français + ambiance' $doublee
Verifier ((Test-Path $doublee) -and $LASTEXITCODE -eq 0) 'FFmpeg écrit une vidéo'
$chemin = $env:PATH
Remove-Item Env:LOBA_BIN -ErrorAction SilentlyContinue
$env:PATH = "$env:SystemRoot\System32;$env:SystemRoot"

# Accueil, puis « Choisir une vidéo » dans le sélecteur de Windows.
$loba = Start-Process "$app\loba.exe" -PassThru
Start-Sleep 8
Verifier ((Ouvert).Count -eq 1) 'la fenêtre est visible'
$h = (Ouvert)[0].MainWindowHandle
[Essai.Souris]::MoveWindow($h, 0, 0, 1000, 700, $true) | Out-Null
[Essai.Souris]::SetForegroundWindow($h) | Out-Null
Start-Sleep 2
Capturer '1-accueil'
$zone = [int[]]::new(4)
[Essai.Souris]::GetClientRect($h, $zone) | Out-Null
$point = [Essai.Souris+Point]::new()
$point.X = 76 + ($zone[2] - 76) / 2 - 76
$point.Y = $zone[3] / 2 + 115
[Essai.Souris]::ClientToScreen($h, [ref]$point) | Out-Null
[Essai.Souris]::SetCursorPos($point.X, $point.Y) | Out-Null
Start-Sleep 1
[Essai.Souris]::mouse_event(2, 0, 0, 0, 0)
[Essai.Souris]::mouse_event(4, 0, 0, 0, 0)
Start-Sleep 5
Capturer '2-selecteur'
Verifier ([Essai.Souris]::FindWindow('#32770', 'Choisir une vidéo') -ne 0) 'le sélecteur de Windows est ouvert'
Set-Clipboard $video
Touches '^v'
Touches '{ENTER}' 8
Capturer '3-video'
Verifier (-not $loba.HasExited) 'Loba ouvre la vidéo choisie'
Stop-Process $loba
Start-Sleep 2

# Une vidéo déjà doublée part tout de suite dans le lecteur. I ouvre la petite fenêtre.
$loba = Start-Process "$app\loba.exe" "`"$doublee`"" -PassThru
Start-Sleep 12
Capturer '4-lecteur'
Verifier (@(Get-Process ffmpeg -ErrorAction SilentlyContinue).Count -gt 0) 'la lecture est en cours'
[Essai.Souris]::SetForegroundWindow((Ouvert)[0].MainWindowHandle) | Out-Null
Touches 'i' 4
Capturer '5-petite-fenetre'
Verifier (-not $loba.HasExited) 'Loba reste ouvert avec la petite fenêtre'
$env:PATH = $chemin

# Même commande que le bouton « Relancer » de la mise à jour, pendant que Loba est ouvert.
$p = Start-Process $installateur '/SILENT /SUPPRESSMSGBOXES /NORESTART /FORCECLOSEAPPLICATIONS /RELANCER=1' -PassThru
$p.WaitForExit(90000) | Out-Null
Verifier ($p.HasExited -and $p.ExitCode -eq 0) 'mise à jour pendant que Loba est ouvert'
Start-Sleep 8
Verifier $loba.HasExited "l'ancienne version est fermée"
Verifier ((Ouvert).Count -eq 1) 'la nouvelle version est ouverte'
Capturer '6-apres-mise-a-jour'
Get-Process loba | Stop-Process
Start-Sleep 2

$p = Start-Process "$app\unins000.exe" '/VERYSILENT /SUPPRESSMSGBOXES /NORESTART' -PassThru -Wait
Start-Sleep 3
Verifier (-not (Test-Path "$app\loba.exe")) 'Loba est retiré'
