# ウィザード(setup.exe)の左の絵を、assets\brand の SVG から作る。作った PNG は packaging\images に入れる(コミットする)。
# ロゴを変えたときに、手元で実行する。CI では動かさない。SVG を描くのに Microsoft Edge を使う。
#
# 使い方: packaging\make-wizard-images.ps1
# 右上の小さい絵は、assets\brand\icons の PNG を、そのまま使う(kinamoci.iss)。
#
# 注意: このファイルは「BOM 付きの UTF-8」で保存すること。
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing

$repo = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
$brand = Join-Path $repo 'assets\brand'
$out = Join-Path $PSScriptRoot 'images'
$edge = Join-Path ${env:ProgramFiles(x86)} 'Microsoft\Edge\Application\msedge.exe'
if (-not (Test-Path $edge)) { throw "Microsoft Edge が見つかりません: $edge" }

# ロゴの中身(正方形)と、「KinaMoci」の文字(wordmark の、色を指定したグループ)を取り出す
$logo = [IO.File]::ReadAllText((Join-Path $brand 'logo.svg'))
$logoBody = [regex]::Match($logo, '(?s)</title>(.*)</svg>').Groups[1].Value
$wordmark = [IO.File]::ReadAllText((Join-Path $brand 'wordmark-light.svg'))
$text = [regex]::Match($wordmark, '(?s)<g fill="#2B2420">.*?</g>').Value
if (-not $logoBody -or -not $text) { throw 'SVG の形が変わったので、このスクリプトを直してください。' }

# 絵の大きさは、100% の画面で 202x386。4 倍で描いてから、縮める
$svg = @"
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 202 386" width="808" height="1544">
<rect width="202" height="386" fill="#F3EBDD"/>
<svg x="41" y="92" width="120" height="120" viewBox="16 18 128 128">$logoBody</svg>
<svg x="26" y="232" width="150" height="31" viewBox="115 27 290 60">$text</svg>
</svg>
"@

$work = Join-Path ([IO.Path]::GetTempPath()) "kinamoci wizard images $PID"
New-Item -ItemType Directory -Force $work, $out | Out-Null
try {
    $page = Join-Path $work 'large.svg'
    $shot = Join-Path $work 'large.png'
    [IO.File]::WriteAllText($page, $svg, (New-Object Text.UTF8Encoding $false))
    # 使っている人の Edge の設定には触れないように、一時のプロファイルで動かす
    $a = @('--headless', '--disable-gpu', '--hide-scrollbars', '--force-device-scale-factor=1', '--window-size=808,1544',
        "--user-data-dir=`"$(Join-Path $work 'profile')`"", "--screenshot=`"$shot`"", "`"$(([Uri]$page).AbsoluteUri)`"")
    Start-Process $edge -ArgumentList $a -Wait
    if (-not (Test-Path $shot)) { throw 'Edge で絵を作れませんでした。' }

    $source = [Drawing.Image]::FromFile($shot)
    try {
        if ($source.Width -ne 808 -or $source.Height -ne 1544) { throw "絵の大きさが違います: $($source.Width)x$($source.Height)" }
        # 画面の拡大率 100%・125%・150%・200% の分
        foreach ($size in @(@(202, 386), @(252, 482), @(303, 579), @(404, 772))) {
            $bitmap = New-Object Drawing.Bitmap $size[0], $size[1], ([Drawing.Imaging.PixelFormat]::Format24bppRgb)
            $g = [Drawing.Graphics]::FromImage($bitmap)
            $g.InterpolationMode = 'HighQualityBicubic'
            $g.PixelOffsetMode = 'HighQuality'
            # 縮めるときに、端の外側の色が混ざらないようにする
            $edgeMode = New-Object Drawing.Imaging.ImageAttributes
            $edgeMode.SetWrapMode('TileFlipXY')
            $whole = New-Object Drawing.Rectangle 0, 0, $size[0], $size[1]
            $g.DrawImage($source, $whole, 0, 0, $source.Width, $source.Height, 'Pixel', $edgeMode)
            $edgeMode.Dispose()
            $g.Dispose()
            $path = Join-Path $out "wizard-large-$($size[0]).png"
            $bitmap.Save($path, [Drawing.Imaging.ImageFormat]::Png)
            $bitmap.Dispose()
            Write-Host "作りました: $path"
        }
    } finally { $source.Dispose() }
} finally {
    Remove-Item -LiteralPath $work -Recurse -Force -ErrorAction SilentlyContinue
}
