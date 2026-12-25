# server.ps1 の関数の確認(登録も、サーバーの停止もしない。一時のフォルダと、一時のレジストリのキーだけを使う)。
#
# 使い方: scripts\windows\test-server.ps1        失敗があれば、終了コード 1
# 一時のレジストリのキー(HKCU:\Software\KinaMociTest-<乱数>)は、終わると消える。HKLM と、入力メソッドの設定には触らない。
#
# 注意: このファイルは「BOM 付きの UTF-8」で保存すること(install.ps1 の説明を参照)。
$ErrorActionPreference = 'Stop'
. "$PSScriptRoot\common.ps1"
. "$PSScriptRoot\server.ps1"

$script:failed = 0
function Check([bool]$ok, [string]$label) {
    if ($ok) { Write-Host "  OK  $label" } else { Write-Host "  NG  $label" -ForegroundColor Red; $script:failed++ }
}
function Expect-Throw([scriptblock]$block, [string]$label) {
    $threw = $false
    try { & $block } catch { $threw = $true }
    Check $threw $label
}

$tmp = Join-Path ([IO.Path]::GetTempPath()) "kinamoci-test-$([guid]::NewGuid().ToString('N').Substring(0, 8))"

Write-Host '== 進み具合のファイルを読む(Read-ReportLines)'
# 書いた側が消したあとや、まだ作る前に読んでも、失敗しないこと(解除の CI で、ときどき落ちていた)
$missing = @(Read-ReportLines (Join-Path ([IO.Path]::GetTempPath()) "kinamoci-no-such-$([guid]::NewGuid().ToString('N')).txt"))
Check ($missing.Count -eq 0) 'ファイルがなければ、何も返さない'
$noDir = @(Read-ReportLines (Join-Path ([IO.Path]::GetTempPath()) "kinamoci-no-such-dir-$([guid]::NewGuid().ToString('N'))\progress.txt"))
Check ($noDir.Count -eq 0) 'フォルダがなくても、何も返さない'
$partial = Join-Path ([IO.Path]::GetTempPath()) "kinamoci-progress-$([guid]::NewGuid().ToString('N')).txt"
[IO.File]::WriteAllText($partial, "##STEP check`r`n##LOG half")
try {
    $lines = @(Read-ReportLines $partial)
    Check (($lines.Count -eq 1) -and ($lines[0].TrimEnd("`r") -eq '##STEP check')) '改行まで書けた行だけを返す'
    # 読んでいる側が開いている間に、書いた側が消せること(Delete を許して開く)
    $held = New-Object IO.FileStream($partial, [IO.FileMode]::Open, [IO.FileAccess]::Read, [IO.FileShare]'ReadWrite, Delete')
    try {
        Remove-Item -LiteralPath $partial -Force
        $pending = @(Read-ReportLines $partial)
        Check ($pending.Count -eq 0) '消す途中のファイルは、何も返さない'
    } finally { $held.Dispose() }
} finally { Remove-Item -LiteralPath $partial -Force -ErrorAction SilentlyContinue }
$runKey = "HKCU:\Software\KinaMociTest-$([guid]::NewGuid().ToString('N').Substring(0, 8))"
New-Item -ItemType Directory -Force $tmp | Out-Null
try {
    $src = Join-Path $tmp 'src dir'          # 空白を含むパス
    $dest = Join-Path $tmp 'dest'
    New-Item -ItemType Directory -Force $src | Out-Null
    foreach ($n in $DataFileNames) { Set-Content -LiteralPath (Join-Path $src $n) -Value "data $n" -Encoding ASCII }
    Set-Content -LiteralPath (Join-Path $src 'server.exe') -Value 'server' -Encoding ASCII
    Set-Content -LiteralPath (Join-Path $src 'ctl.exe') -Value 'ctl' -Encoding ASCII
    Set-Content -LiteralPath (Join-Path $src 'a.dll') -Value 'dll' -Encoding ASCII

    Write-Host '== 元のファイルの確認'
    Assert-ServerSources (Join-Path $src 'server.exe') (Join-Path $src 'ctl.exe') $src
    Check $true '全部そろっていれば、通る'
    Expect-Throw { Assert-ServerSources (Join-Path $src 'nothing.exe') (Join-Path $src 'ctl.exe') $src } 'サーバーがなければ、例外'
    Expect-Throw { Assert-ServerSources (Join-Path $src 'server.exe') (Join-Path $src 'ctl.exe') (Join-Path $tmp 'nodata') } '辞書がなければ、例外'

    Write-Host '== フォルダ名のハッシュ'
    $files = @((Join-Path $src 'a.dll'), (Join-Path $src 'server.exe'), (Join-Path $src 'ctl.exe'))
    $h1 = Get-ReleaseHash $files
    Check ($h1 -match '^[0-9a-f]{12}$') '12 文字の 16 進数'
    Check ($h1 -eq (Get-ReleaseHash $files)) '同じ内容なら、同じ'
    Set-Content -LiteralPath (Join-Path $src 'server.exe') -Value 'server2' -Encoding ASCII
    Check ($h1 -ne (Get-ReleaseHash $files)) 'サーバーが変われば、変わる'

    Write-Host '== ファイルのコピー(一時の名前に書いてから、付け替える)'
    $d = Join-Path $dest 'f.bin'
    New-Item -ItemType Directory -Force $dest | Out-Null
    Check (Copy-FileAtomic (Join-Path $src 'a.dll') $d) '新しいファイルは、コピーする'
    Check (-not (Copy-FileAtomic (Join-Path $src 'a.dll') $d)) '同じ内容なら、コピーしない'
    Set-Content -LiteralPath (Join-Path $src 'a.dll') -Value 'dll changed' -Encoding ASCII
    Check (Copy-FileAtomic (Join-Path $src 'a.dll') $d) '内容が違えば、置き換える'
    Check ((Get-Content -LiteralPath $d -Raw).Trim() -eq 'dll changed') '置き換えた中身が、新しい'
    Check (-not (Test-Path -LiteralPath "$d.tmp")) '一時のファイルが、残らない'
    # 開いたままのファイルは、置き換えられない。そのとき、元のファイルは壊れず、一時のファイルも残らない
    $stream = [IO.File]::Open($d, 'Open', 'Read', 'None')
    try {
        Set-Content -LiteralPath (Join-Path $src 'a.dll') -Value 'dll locked' -Encoding ASCII
        Expect-Throw { [void](Copy-FileAtomic (Join-Path $src 'a.dll') $d) } '使用中のファイルは、例外'
    } finally { $stream.Dispose() }
    Check ((Get-Content -LiteralPath $d -Raw).Trim() -eq 'dll changed') '失敗しても、元のファイルは壊れていない'
    Check (-not (Test-Path -LiteralPath "$d.tmp")) '失敗しても、一時のファイルが残らない'

    Write-Host '== 辞書'
    $data = Join-Path $tmp 'data'
    $size = Get-ServerDataSize $src $data
    Check ($size -gt 0) '空の場所には、全部のコピーが要る'
    $copied = Sync-ServerData $src $data
    Check ($copied.Count -eq $DataFileNames.Count) '全部、コピーする'
    Check ((Get-ServerDataSize $src $data) -eq 0) 'そろえたあとは、コピーが要らない'
    Check ((Sync-ServerData $src $data).Count -eq 0) 'もう一度は、何もコピーしない'
    Set-Content -LiteralPath (Join-Path $src 'sudachi.kmdic') -Value 'new sudachi content' -Encoding ASCII
    $again = Sync-ServerData $src $data
    Check (($again.Count -eq 1) -and ($again[0] -eq 'sudachi.kmdic')) '変わった辞書だけ、コピーする'
    # 入れたときのハッシュの記録(.sha256)があれば、入れ先を読み直さずに「同じ」と決める(同じ大きさで中身が違うものは、記録がなければ見つかる)
    Check (Test-Path -LiteralPath (Join-Path $data 'sudachi.kmdic.sha256')) '入れたときの、ハッシュの記録が残る'
    $same = Join-Path $data 'mozc.kmcon'
    $before = (Get-FileHash -LiteralPath $same -Algorithm SHA256).Hash
    Check ((Get-Content -LiteralPath "$same.sha256" -TotalCount 1).Trim() -eq $before) '記録は、内容のハッシュ'
    Remove-Item -LiteralPath "$same.sha256" -Force
    Check ((Sync-ServerData $src $data).Count -eq 0) '記録がなくても、同じなら、コピーしない'
    Check (Test-Path -LiteralPath "$same.sha256") '記録は、作り直す'
    Write-Host '== パッケージのハッシュの一覧'
    $pk = Join-Path $tmp 'pk'; New-Item -ItemType Directory -Force (Join-Path $pk 'data') | Out-Null
    Set-Content -LiteralPath (Join-Path $pk 'data\x.bin') -Value 'abc' -Encoding ASCII
    $real = (Get-FileHash -LiteralPath (Join-Path $pk 'data\x.bin') -Algorithm SHA256).Hash
    Set-Content -LiteralPath (Join-Path $pk 'manifest.sha256') -Value ('{0}  data/x.bin' -f ('A' * 64)) -Encoding ASCII
    Import-HashManifest $pk
    Check ((Get-PackageFileHash (Join-Path $pk 'data\x.bin')) -eq ('A' * 64)) '一覧にあれば、その値(読まない)'
    Set-Content -LiteralPath (Join-Path $pk 'other.bin') -Value 'z' -Encoding ASCII
    Check ((Get-PackageFileHash (Join-Path $pk 'other.bin')) -eq (Get-FileHash -LiteralPath (Join-Path $pk 'other.bin') -Algorithm SHA256).Hash) '一覧になければ、計算する'
    Import-HashManifest $tmp
    Expect-Throw { Assert-FreeSpace $tmp ([long]::MaxValue / 2) } '空き容量が足りなければ、例外'
    Assert-FreeSpace $tmp 1KB
    Check $true '少ないコピーなら、通る'

    Write-Host '== ログオンのときの起動(一時のキー)'
    $exe = Join-Path $src 'server.exe'    # 空白を含むパス
    Check ($null -eq (Get-ServerRun $runKey)) '最初は、なし'
    Check (-not (Remove-ServerRun $runKey)) 'ないものを外しても、失敗しない($false)'
    Set-ServerRun $exe $runKey
    $v = Get-ServerRun $runKey
    Check ($v -eq "`"$exe`"") '引用符で囲んだパスが入る'
    Set-ServerRun $exe $runKey
    Check ((Get-Item $runKey).ValueCount -eq 1) '2 回登録しても、1 つ'
    Check (Remove-ServerRun $runKey) '外す($true)'
    Check ($null -eq (Get-ServerRun $runKey)) '外したあとは、なし'

    Write-Host '== ログオンのときのタスクの中身(登録はしない)'
    $account = [Security.Principal.WindowsIdentity]::GetCurrent().Name
    $def = New-ServerTaskDefinition $exe $account
    Check ($def.Actions[0].Execute -eq $exe) '空白を含むパスが、そのまま入る'
    Check ($def.Principal.RunLevel -eq 'Limited') '管理者の権限では動かさない'
    Check ($def.Principal.LogonType -eq 'Interactive') 'ログオンしている本人として動く'
    Check ($def.Settings.ExecutionTimeLimit -eq 'PT0S') '時間の制限なし(既定の 3 日で止められない)'
    Check (-not $def.Settings.DisallowStartIfOnBatteries) '電池でも起動する'
    Check (-not $def.Settings.StopIfGoingOnBatteries) '電池に切り替わっても止めない'
    Check (-not $def.Settings.Hidden) 'タスク スケジューラに見える(利用者が無効にできる)'

    Write-Host '== ctl が、標準エラーに出して、失敗で終わるとき(起動したばかりのサーバー)'
    $fake = Join-Path $tmp 'fake-ctl.cmd'
    Set-Content -LiteralPath $fake -Value "@echo error: the server does not answer 1>&2`n@exit /b 4" -Encoding ASCII
    $saved = $ErrorActionPreference
    $ErrorActionPreference = 'Stop'
    try { $r = Invoke-Ctl $fake @('status') } finally { $ErrorActionPreference = $saved }
    Check ($r.Code -eq 4) '$ErrorActionPreference が Stop でも、例外にならず、終了コードを返す'
    Check ((Test-ServerRunning $fake) -eq $null) '答えないときは、動いているかどうか分からない($null)'
    # わざと失敗させた ctl の終了コードを残さない(スクリプト全体の終了コードになってしまう)
    $global:LASTEXITCODE = 0
    Write-Host '== ctl がないとき'
    Check ((Invoke-Ctl (Join-Path $tmp 'none.exe') @('status')).Code -eq -1) 'Invoke-Ctl は、コード -1'
    Check ($null -eq (Test-ServerRunning (Join-Path $tmp 'none.exe'))) '動いているかは、分からない($null)'
    Check (-not (Stop-KinaMociServer (Join-Path $tmp 'none.exe'))) '止められない($false)'

    # 本物の ctl があれば、読むだけの `status` を呼ぶ(`stop` は、この PC の本物のサーバーを止めるので、呼ばない)
    $realCtl = Join-Path $PSScriptRoot '..\..\target\release\kinamoci-ctl.exe'
    if (Test-Path -LiteralPath $realCtl) {
        Write-Host '== 本物の kinamoci-ctl(status だけ)'
        $r = Invoke-Ctl $realCtl @('status')
        Check (($r.Code -eq 0) -or ($r.Code -eq 3)) "終了コードは、0(動いている)か 3(動いていない): $($r.Code)"
        Check ($r.Output -match '^(running|not running)') "出力は running / not running で始まる: $($r.Output)"
    }
}
finally {
    Remove-Item -LiteralPath $tmp -Recurse -Force -ErrorAction SilentlyContinue
    Remove-Item -Path $runKey -Recurse -Force -ErrorAction SilentlyContinue
}

if ($script:failed -gt 0) { Write-Host "失敗: $script:failed 件" -ForegroundColor Red; exit 1 }
Write-Host '全部通りました。' -ForegroundColor Green
# 最後に動かした外部コマンドの終了コードを、スクリプトの終了コードにしない
exit 0
