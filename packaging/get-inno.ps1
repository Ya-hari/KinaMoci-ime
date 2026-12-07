# Inno Setup (pinned version, checked by SHA256) を、指定のフォルダに「持ち運べる形」で展開する。CI とリリースで使う。
# 使い方: packaging\get-inno.ps1 -Dir <展開先>     ISCC.exe が <展開先> にできる
param([Parameter(Mandatory)][string]$Dir)
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$exe = Join-Path ([IO.Path]::GetTempPath()) 'innosetup-6.7.4.exe'
Invoke-WebRequest -UseBasicParsing https://github.com/jrsoftware/issrc/releases/download/is-6_7_4/innosetup-6.7.4.exe -OutFile $exe
if ((Get-FileHash $exe -Algorithm SHA256).Hash -ne 'a549929319f9120716677c685535ca4671e4b937b5fdc87e2585f32d8eb30e8c') { throw 'Inno Setup のハッシュが違います' }
$p = Start-Process $exe -ArgumentList '/VERYSILENT', '/SUPPRESSMSGBOXES', '/CURRENTUSER', '/PORTABLE=1', "/DIR=`"$Dir`"", '/NOICONS' -Wait -PassThru
if ($p.ExitCode -ne 0) { throw "Inno Setup を展開できませんでした(終了コード $($p.ExitCode))" }
