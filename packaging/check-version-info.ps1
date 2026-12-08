# 配る実行ファイル・DLL に、版の情報(製品名・版・説明・著作権)が入っているかを確かめる。足りなければ、例外。
# CI(ビルドしたもの)と、package.ps1(配るもの)が使う。setup.exe は -Files で指定する。
#
# 使い方: packaging\check-version-info.ps1 -Version 0.1.1 -Dir target\release
#         packaging\check-version-info.ps1 -Version 0.1.1 -Files dist\KinaMoci-0.1.1-setup.exe
#
# 注意: このファイルは「BOM 付きの UTF-8」で保存すること。
param(
    [Parameter(Mandatory)][string]$Version,
    [string]$Dir,
    [string[]]$Files
)
$ErrorActionPreference = 'Stop'
if ($Dir) {
    $Files = 'kinamoci_tsf.dll', 'kinamoci-server.exe', 'kinamoci-ctl.exe', 'kinamoci-settings.exe' | ForEach-Object { Join-Path $Dir $_ }
}
if (-not $Files) { throw '-Dir か -Files を指定してください。' }

$bad = @()
foreach ($f in $Files) {
    $path = (Resolve-Path -LiteralPath $f).Path
    $info = [Diagnostics.FileVersionInfo]::GetVersionInfo($path)
    $name = Split-Path -Leaf $path
    # Inno Setup は、文字の欄の後ろを空白で埋めることがあるので、Trim する
    $expected = @{ ProductName = 'KinaMoci'; FileVersion = $Version; ProductVersion = $Version; LegalCopyright = 'Copyright (c) ya-hari' }
    foreach ($key in $expected.Keys) {
        $actual = "$($info.$key)".Trim()
        if ($actual -cne $expected[$key]) { $bad += "$name の $key が「$actual」です(「$($expected[$key])」のはず)" }
    }
    if (-not "$($info.FileDescription)".Trim()) { $bad += "$name の FileDescription が空です" }
    # 数字の版(エクスプローラーや署名の検査が見る方)
    $numbers = "$($info.FileMajorPart).$($info.FileMinorPart).$($info.FileBuildPart)"
    if ($numbers -ne ($Version -replace '[-+].*$', '')) { $bad += "$name の数字の版が $numbers です" }
    Write-Host ("{0}: {1} {2} / {3} / {4}" -f $name, "$($info.ProductName)".Trim(), "$($info.FileVersion)".Trim(), "$($info.FileDescription)".Trim(), "$($info.LegalCopyright)".Trim())
}
if ($bad.Count -gt 0) { throw ("版の情報が足りません:`n  " + ($bad -join "`n  ")) }
