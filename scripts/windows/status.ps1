# KinaMoci の入力メソッドの登録の状態を調べる(読むだけ。何も変更しない。管理者権限は要らない)。
#
# 使い方: scripts\windows\status.ps1
# install.ps1 の前後に実行して、結果を比べる。
#
# 終了コード: 0 = すべて OK / 1 = NG がある / 2 = 注意だけがある。NG や注意があれば、復旧の案内を出す。
#
# 注意: このファイルは「BOM 付きの UTF-8」で保存すること(install.ps1 の説明を参照)。
param(
    # 「選択中の入力メソッド」の記録だけを調べて、問題がなければ終了コード 0、注意なら 2 で終わる(uninstall.ps1 が使う)
    [switch]$OnlySelectedProfile
)
$ErrorActionPreference = 'Continue'
. "$PSScriptRoot\common.ps1"
. "$PSScriptRoot\server.ps1"
$clsid = $ClsidKinaMoci
$profileId = $ProfileKinaMoci
$langid = $LangId
$summary = @()

function Show-Key($path) {
    if (-not (Test-Path $path)) { Write-Host "  (なし) $path"; return $false }
    $keys = @(Get-Item $path) + @(Get-ChildItem $path -Recurse -ErrorAction SilentlyContinue)
    foreach ($k in $keys) {
        Write-Host "  $($k.Name)"
        foreach ($n in $k.GetValueNames()) {
            Write-Host ("      [{0}] = {1}" -f $(if ($n) { $n } else { '(既定)' }), $k.GetValue($n))
        }
    }
    return $true
}
function Check($ok, $label) {
    $script:summary += [pscustomobject]@{ 結果 = $(if ($ok) { 'OK' } else { 'NG' }); 項目 = $label }
}

# 日本語で「いま選択中」と記録されている入力メソッドが、このユーザーで使えるものを指しているか。
# 使えないもの(登録が消えた、このユーザーが無効にした、または、このユーザーには有効になっていない)を指していると、
# 解除のあとにどの入力メソッドも使えなくなった事例がある。ただし、指していても入力できる場合もあるので、NG ではなく「注意」にする。
# 順番が大事: 登録が消えていれば、言語リストに残っていても、使えない(先に、登録の有無を見る)。
function Test-SelectedProfile {
    $asmKey = "HKCU:\Software\Microsoft\CTF\Assemblies\0x00000411\$KeyboardCategory"
    $a = Get-ItemProperty $asmKey -ErrorAction SilentlyContinue
    if (-not $a -or -not $a.Default) { Write-Host '  選択中の入力メソッドの記録: なし'; return $true }
    $cur = "$($a.Default)"; $curProfile = "$($a.Profile)"
    if ($cur -eq '{00000000-0000-0000-0000-000000000000}') { Write-Host '  選択中の入力メソッドの記録: キーボードレイアウト(入力メソッドではない)'; return $true }
    $listed = $false
    Get-ChildItem $UserProfileKey -ErrorAction SilentlyContinue | ForEach-Object {
        if ($_.GetValueNames() -contains "0411:$cur$curProfile") { $listed = $true }
    }
    $profKey = "HKLM:\SOFTWARE\Microsoft\CTF\TIP\$cur\LanguageProfile\$LangId\$curProfile"
    $prof = Get-ItemProperty $profKey -ErrorAction SilentlyContinue
    $registered = Test-Path "HKLM:\SOFTWARE\Microsoft\CTF\TIP\$cur"
    $name = if ($prof -and $prof.Description) { $prof.Description } else { '(名前不明)' }
    Write-Host "  選択中の入力メソッドの記録: $cur $curProfile ($name)"
    if (-not $registered) {
        Write-Host '    → 注意: この入力メソッドは、もう登録されていない(言語リストに残っていても、使えない)'
        return $false
    }
    $userProf = Get-ItemProperty "HKCU:\Software\Microsoft\CTF\TIP\$cur\LanguageProfile\$LangId\$curProfile" -ErrorAction SilentlyContinue
    if ($userProf -and $userProf.Enable -eq 0) {
        Write-Host '    → 注意: このユーザーが、この入力メソッドを無効にしている(HKCU の Enable = 0)'
        return $false
    }
    if ($listed) { Write-Host '    → このユーザーの言語リストにある'; return $true }
    if ($prof -and $prof.Enable -eq 1) { Write-Host '    → HKLM で既定で有効'; return $true }
    Write-Host '    → 注意: 登録はあるが、このユーザーには有効になっていない(言語リストになく、HKLM でも既定で有効ではない)'
    return $false
}
function Warn($ok, $label) {
    $script:summary += [pscustomobject]@{ 結果 = $(if ($ok) { 'OK' } else { '注意' }); 項目 = $label }
}

if ($OnlySelectedProfile) {
    $ok = Test-SelectedProfile
    if (-not $ok) {
        Write-Host '  どの入力メソッドも使えなくなったときは、Win+Space で入力メソッドを選び直すか、Win+R で ctfmon を実行してください。'
        Write-RecoveryHint
    }
    exit $(if ($ok) { 0 } else { 2 })
}
Write-Host '== 1. COM のクラス (HKLM\SOFTWARE\Classes\CLSID)'
$comKey = "HKLM:\SOFTWARE\Classes\CLSID\$clsid"
$hasCom = Show-Key $comKey
$dll = (Get-ItemProperty "$comKey\InprocServer32" -ErrorAction SilentlyContinue).'(default)'
$threading = (Get-ItemProperty "$comKey\InprocServer32" -ErrorAction SilentlyContinue).ThreadingModel
Check $hasCom 'COM のクラスが登録されている'
Check ($dll -and (Test-Path -LiteralPath $dll)) "登録された DLL のファイルがある ($dll)"
Check ($threading -eq 'Apartment') 'ThreadingModel が Apartment'

Write-Host '== 2. TSF の入力メソッド (HKLM\SOFTWARE\Microsoft\CTF\TIP)'
$tipKey = "HKLM:\SOFTWARE\Microsoft\CTF\TIP\$clsid"
$hasTip = Show-Key $tipKey
Check $hasTip 'TSF に入力メソッドとして登録されている'
Check (Test-Path "$tipKey\LanguageProfile\$langid\$profileId") '日本語(0x0411)のプロファイルがある'
$cat = "$tipKey\Category\Category"
Check (Test-Path "$cat\$KeyboardCategory") 'カテゴリ: キーボードの入力メソッド'
Check (Test-Path "$cat\$DisplayAttributeCategory") 'カテゴリ: 表示属性(下線)の提供'
Check (Test-Path "$cat\$ImmersiveCategory") 'カテゴリ: ストアアプリ(AppContainer)で使える(検索窓など)'
# 片方だけ残った(COM だけ、TSF だけ)状態は、解除や更新が途中で失敗したしるし
$reg = Get-KinaMociRegistration
$halfRegistered = ($reg.Com -xor $reg.Tip)
Check (-not $halfRegistered) '登録が、片方だけ残っていない(COM のクラスと TSF の入力メソッドが、両方ある、または、両方ない)'

Write-Host '== 3. 有効になっているか(Win+Space に出るか)'
# 登録のとき、プロファイルを「既定で有効」にしている。そのため、このユーザーの言語リストに追加しなくても、Win+Space に出る
# (Microsoft IME は逆で、HKLM では無効にして、ユーザーが追加すると有効になる)
$tipEnable = (Get-ItemProperty $tipKey -ErrorAction SilentlyContinue).Enable
$profileKey = "$tipKey\LanguageProfile\$langid\$profileId"
$profileEnable = (Get-ItemProperty $profileKey -ErrorAction SilentlyContinue).Enable
$userKey = "HKCU:\Software\Microsoft\CTF\TIP\$clsid\LanguageProfile\$langid\$profileId"
$userEnable = (Get-ItemProperty $userKey -ErrorAction SilentlyContinue).Enable
Write-Host "  HKLM の入力メソッド Enable = $tipEnable / HKLM のプロファイル Enable = $profileEnable / HKCU の上書き Enable = $(if ($null -eq $userEnable) { '(なし)' } else { $userEnable })"
Check ($tipEnable -eq 1) '入力メソッドが有効(HKLM の Enable = 1)'
Check ($profileEnable -eq 1) '日本語のプロファイルが既定で有効(HKLM の Enable = 1)'
Check ($userEnable -ne 0) 'このユーザーが無効にしていない(HKCU の Enable が 0 でない)'
$inList = $false
Get-ChildItem $UserProfileKey -ErrorAction SilentlyContinue | ForEach-Object {
    $k = $_
    $k.GetValueNames() | Where-Object { $_ -match '^[0-9A-Fa-f]{4}:' -and $_ -like "*$clsid*" } | ForEach-Object { $script:inList = $true }
}
# 参考: 設定の「言語リスト」(Microsoft IME などをユーザーが追加するところ)に、KinaMoci が入っているか。入っていなくてよい
Write-Host "  (参考)このユーザーの言語リストへの追加: $(if ($inList) { 'あり' } else { 'なし。既定で有効なので、なくても Win+Space に出る' })"
Write-Host '== 3b. 選択中の入力メソッドの記録と、戻り先(解除のあとに、どの IME も使えなくなる事例の確認)'
$selOk = Test-SelectedProfile
Warn $selOk '選択中の入力メソッドの記録が、このユーザーで使えるものを指している'
$otherCount = Get-OtherJapaneseImeCount
$hasMsIme = Test-MicrosoftImeAvailable
Write-Host "  KinaMoci 以外に、使える日本語の入力メソッド(言語リストにあり、登録も残っているもの): $otherCount 個 / Microsoft IME: $(if ($hasMsIme) { 'あり' } else { 'なし' })"
Warn ($otherCount -gt 0) 'KinaMoci 以外に、使える日本語の入力メソッドがある(解除したときの戻り先)'
Warn $hasMsIme 'Microsoft IME が、日本語の言語リストにある(install.ps1 は、ないと登録を止める)'

Write-Host '== 4. 実行中のプロセスが読み込んでいるか(DLL のパスつき)'
$loaded = @()
Get-Process -ErrorAction SilentlyContinue | ForEach-Object {
    $proc = $_
    try { $m = $proc.Modules | Where-Object { $_.ModuleName -eq 'kinamoci_tsf.dll' }; if ($m) { $loaded += ("{0} (pid {1}): {2}" -f $proc.ProcessName, $proc.Id, $m.FileName) } } catch { }
}
if ($loaded.Count -gt 0) {
    $loaded | ForEach-Object { Write-Host "  $_" }
    if ($dll) {
        $stale = @($loaded | Where-Object { $_ -notlike "*$dll" })
        if ($stale.Count -gt 0) { Write-Host '  ※ 登録中の DLL とは別の(古い)DLL を読み込んだままのアプリがある。そのアプリを開き直すと、新しい DLL になる' }
    }
} else { Write-Host '  (なし)' }
Write-Host '== 5. ファイルとログ'
$root = Join-Path $env:ProgramFiles 'KinaMoci'
if (Test-Path $root) {
    Get-ChildItem $root -Recurse -File | ForEach-Object { Write-Host ("  {0}  ({1:N0} KB)" -f $_.FullName, ($_.Length / 1KB)) }
} else { Write-Host "  (なし) $root" }
$log = Join-Path $env:LOCALAPPDATA 'KinaMoci\log\tsf.log'
if (Test-Path $log) { Write-Host "  ログ: $log(最後の 10 行)"; Get-Content $log -Tail 10 | ForEach-Object { Write-Host "      $_" } } else { Write-Host "  (ログなし) $log" }
if (-not (Test-Path $log)) { Write-Host '  ※ ログは、起動(activated)・終了(deactivated)・登録・エラーのときに書く。キーを打つたびには書かない。ファイルがないのは、このビルドを読み込んだアプリがまだない、という意味' }
$disable = Join-Path $env:LOCALAPPDATA 'KinaMoci\disable'
$disableMachine = Join-Path $env:ProgramFiles 'KinaMoci\disable'
Write-Host "  緊急停止のファイル: 本人用=$(if (Test-Path $disable) { 'あり(IME はキーを受け取らない)' } else { 'なし' }) / 全員用(Program Files。検索窓などのストアアプリも見る)=$(if (Test-Path $disableMachine) { 'あり(IME はキーを受け取らない)' } else { 'なし' })"

Write-Host '== 6. サーバー(変換を担当するプロセス)'
$ctl = Find-KinaMociCtl
$serverProcs = @(Get-Process -Name 'kinamoci-server' -ErrorAction SilentlyContinue)
if ($serverProcs.Count -gt 0) {
    foreach ($sp in $serverProcs) {
        $spPath = try { $sp.Path } catch { $null }
        Write-Host ("  プロセス: pid {0} {1}" -f $sp.Id, $(if ($spPath) { $spPath } else { '(パスを読めない。ほかのユーザーか、昇格したプロセス)' }))
    }
} else { Write-Host '  プロセス: なし' }
$serverRunning = $null
if ($ctl) {
    $st = Invoke-Ctl $ctl @('status')
    $serverRunning = if ($st.Code -eq 0) { $true } elseif ($st.Code -eq 3) { $false } else { $null }
    Write-Host "  このユーザーのサーバー(kinamoci-ctl status): $($st.Output)"
} else { Write-Host '  kinamoci-ctl が見つかりません(サーバーを入れていない、または、-NoServer で登録した)' }
$task = Get-ServerTask
$runValue = Get-ServerRun
Write-Host "  ログオンのときの起動(タスクスケジューラ): $(if ($task) { "$ServerTaskPath$($task.TaskName) 状態=$($task.State) 実行=$($task.Actions[0].Execute)" } else { 'なし' })"
Write-Host "  ログオンのときの起動(HKCU の Run $RunValueName。タスクを登録できなかったときの代わり): $(if ($runValue) { $runValue } else { 'なし' })"
if ($task) {
    Write-Host '  ※ 自動起動を止めるには: Windows の「スタートアップ アプリ」には出ない。「タスク スケジューラ」(taskschd.msc)を開き、'
    Write-Host "     「タスク スケジューラ ライブラリ > KinaMoci」の $($task.TaskName) を右クリックして「無効」(管理者の確認が要ることがある)。"
    Write-Host '     止めても、KinaMoci で打ち始めると、DLL がサーバーを起動する。KinaMoci ごと止めるには、docs\recovery.md の緊急停止。'
}
$autoStart = ($task -and $task.State -ne 'Disabled') -or [bool]$runValue
$dataDir = Join-Path $env:ProgramFiles 'KinaMoci\data'
$missingData = @($DataFileNames | Where-Object { -not (Test-Path -LiteralPath (Join-Path $dataDir $_)) })
Write-Host "  辞書($dataDir): $(if ($missingData.Count -eq 0) { 'そろっている' } else { '足りない: ' + ($missingData -join '、') })"
Write-Host '  ※ サーバーがなくても、打てる(変換はできず、ひらがなで確定する)。止まっていると、DLL は起動を試み(ストアアプリ・管理者のアプリを除く)、5 秒・30 秒・60 秒の間でつなぎ直す'
Warn ($serverRunning -eq $true) 'このユーザーのサーバーが動いている(変換できる)'
Warn ($missingData.Count -eq 0) '辞書が、そろっている'
Warn $autoStart 'ログオンのときに、サーバーが起動する(タスクスケジューラ、または HKCU の Run)'

Write-Host ''
Write-Host '== まとめ'
$summary | Format-Table -AutoSize | Out-String | Write-Host

$ng = @($summary | Where-Object { $_.結果 -eq 'NG' }).Count
$warn = @($summary | Where-Object { $_.結果 -eq '注意' }).Count
# 登録がまったくない(インストール前、または解除のあと)ときの NG は、異常ではない
$notRegistered = (-not $reg.Com) -and (-not $reg.Tip)
if ($notRegistered) {
    Write-Host '※ KinaMoci は、登録されていません(インストール前、または解除のあとの状態です。上の NG は、登録がないことを示すだけです)。'
    $exitCode = if ($selOk -and $otherCount -gt 0) { 0 } else { 2 }
} elseif ($halfRegistered -or $ng -gt 0) { $exitCode = 1 }
elseif ($warn -gt 0) { $exitCode = 2 }
else { $exitCode = 0 }
if ($exitCode -ne 0) { Write-RecoveryHint }
exit $exitCode
