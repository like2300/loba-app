# Crée loba_<version>_windows.exe. Il faut Inno Setup 6 et Python.
# Avant : « android/ffmpeg.sh windows » sous Linux, puis ses deux programmes dans target\ffmpeg.
$ErrorActionPreference = 'Stop'
Set-Location "$PSScriptRoot\..\.."
$version = (Select-String -Path Cargo.toml -Pattern '^version = "(.*)"').Matches[0].Groups[1].Value

cargo build --release --locked
if ($LASTEXITCODE) { exit 1 }

$env:PYTHONUTF8 = 1
$dossier = New-Item -ItemType Directory -Force target\licences
$licences = python paquet\licences-rust.py x86_64-pc-windows-msvc
if ($LASTEXITCODE) { exit 1 }
$utf8 = [Text.UTF8Encoding]::new($true)
[IO.File]::WriteAllLines("$dossier\rust-crates-LICENSES.txt", $licences, $utf8)
# L'installateur reconnaît les accents avec cette marque au début du fichier.
[IO.File]::WriteAllText("$dossier\loba-LICENSE.txt", [IO.File]::ReadAllText("$PWD\LICENSE"), $utf8)

$iscc = "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe"
& $iscc /Qp "/DVersion=$version" paquet\windows\loba.iss
if ($LASTEXITCODE) { exit 1 }
Get-Item "loba_${version}_windows.exe"
