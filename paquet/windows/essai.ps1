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

# Le système seul, sans ffmpeg installé à part, dans un dossier avec un accent.
$videos = New-Item -ItemType Directory -Force "$env:TEMP\Vidéos d'été"
$video = "$videos\Essai - 01.mkv"
& "$app\ffmpeg.exe" -v error -version | Out-Null
Copy-Item docs\sintel-original.mp4 $video
$chemin = $env:PATH
$env:PATH = "$env:SystemRoot\System32;$env:SystemRoot"
$loba = Start-Process "$app\loba.exe" "`"$video`"" -PassThru
$env:PATH = $chemin
Start-Sleep 12
Verifier (-not $loba.HasExited) 'Loba reste ouvert avec une vidéo'
Verifier ((Ouvert).Count -eq 1) 'la fenêtre est visible'
Capturer '1-video'

# Même commande que le bouton « Relancer » de la mise à jour, pendant que Loba est ouvert.
$p = Start-Process $installateur '/SILENT /SUPPRESSMSGBOXES /NORESTART /FORCECLOSEAPPLICATIONS /RELANCER=1' -PassThru
$p.WaitForExit(90000) | Out-Null
Verifier ($p.HasExited -and $p.ExitCode -eq 0) 'mise à jour pendant que Loba est ouvert'
Start-Sleep 8
Verifier $loba.HasExited "l'ancienne version est fermée"
Verifier ((Ouvert).Count -eq 1) 'la nouvelle version est ouverte'
Capturer '2-apres-mise-a-jour'
Get-Process loba | Stop-Process
Start-Sleep 2

$p = Start-Process "$app\unins000.exe" '/VERYSILENT /SUPPRESSMSGBOXES /NORESTART' -PassThru -Wait
Start-Sleep 3
Verifier (-not (Test-Path "$app\loba.exe")) 'Loba est retiré'
