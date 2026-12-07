# KinaMoci の入力メソッドの登録を消す。管理者権限が必要(足りなければ、昇格し直す)。
#
# 使い方:
#   scripts\windows\uninstall.ps1          # 登録を消す
#   scripts\windows\uninstall.ps1 -Clean   # さらに、コピーしたもの・スタートメニュー・「アプリと機能」の項目も消す(使用中のものは残る)
#   scripts\windows\uninstall.ps1 -Force   # KinaMoci 以外に使える日本語の入力メソッドがなくても、消す
#   scripts\windows\uninstall.ps1 -Pause   # 終わったときに、Enter を待つ(「アプリと機能」から実行するとき)
# 「アプリと機能」の「アンインストール」は、%ProgramFiles%\KinaMoci\scripts\ のこのスクリプトを、-Clean -Pause で実行する。
#
# 入力できなくならないための決まり:
#  - 始める前に(昇格する前の、使っている本人のプロセスで)、KinaMoci 以外に使える日本語の入力メソッドがあるかを確かめる。
#    なければ、何も変更せずに止まる(-Force で、承知のうえで進める)
#  - regsvr32 の終了コードを見る。消えなかったものがあれば、COM のクラスと TSF の入力メソッドを別々に、直接消す。
#    それでも残ったら、失敗(終了コード 1)にして、復旧の案内を出す
#  - 終わったあとで、昇格する前の、本人のプロセスで、選択中の入力メソッドの記録を確かめる。使えないものを指していれば、
#    注意(終了コード 2)にして、復旧の案内を出す
#  - -Clean は、登録が消えたときだけ行う。サーバーの実行ファイルを消すので、先に、本人のサーバーを止める
#  - 登録が消えたら、ログオンのときの起動(タスクスケジューラの \KinaMoci\ と、HKCU の Run)を外して、サーバーを止める。設定(%APPDATA%\KinaMoci)は消さない
#
# 終了コード: 0 = 消えた / 1 = 失敗(登録が残った、など)/ 2 = 消えたが、選択中の入力メソッドの記録に注意がある
#
# 注意: このファイルは「BOM 付きの UTF-8」で保存すること(install.ps1 の説明を参照)。
param(
    [switch]$Clean,
    # KinaMoci 以外に使える日本語の入力メソッドがなくても、消す
    [switch]$Force,
    # 終わったときに、使っている本人のウィンドウで、Enter を待つ
    [switch]$Pause,
    # 昇格し直した側のウィンドウで動いているとき(終わったときに、結果が読めるよう、Enter を待つ。事前の確認は、昇格の前に済んでいる)
    [switch]$Elevated
)
$ErrorActionPreference = 'Stop'
. "$PSScriptRoot\common.ps1"
. "$PSScriptRoot\server.ps1"
. "$PSScriptRoot\appentry.ps1"

# 本人のサーバーを止める(使っている本人のプロセスで。ほかのユーザーのサーバーは、そのユーザーが止める)。
function Stop-ServerSide {
    if (-not $script:ctl) { return }
    if ((Test-ServerRunning $script:ctl) -eq $true) {
        if (Stop-KinaMociServer $script:ctl) { Write-Host 'サーバーを止めました。' }
        else { Write-Host 'サーバーを止められませんでした(固まっているおそれ。タスクマネージャーで kinamoci-server を終了してください)。' -ForegroundColor Yellow }
    }
}

# 登録を消したあとの、本人側の後片付け: ログオンのときの起動を外して、サーバーを止める。
function Remove-ServerSide {
    # タスクは、昇格した側(Invoke-Unregister のあと)で消す。ここは、前の版の Run
    try { if (Remove-ServerRun) { Write-Host 'ログオンのときの起動を外しました(HKCU の Run)。' } }
    catch { Write-Host "ログオンのときの起動を外せませんでした: $_" -ForegroundColor Yellow }
    Stop-ServerSide
}

function Wait-Enter {
    if ($Elevated) { Read-Host '結果を読んだら、Enter を押すと閉じます' | Out-Null }
}

function Exit-Script([int]$code) {
    if ($Pause -and -not $Elevated) { Read-Host '結果を読んだら、Enter を押すと閉じます' | Out-Null }
    exit $code
}

# 解除のあとで、選択中の入力メソッドの記録が、使えないものを指していないかを確かめる(読むだけ)。0 = 問題なし、2 = 注意。
function Invoke-PostCheck {
    Write-Host '--- 解除後の確認(選択中の入力メソッド)'
    # ファイル(status.ps1)は呼ばない。-Clean は、インストール先のスクリプトも消すため
    if (Test-SelectedProfile) { return 0 }
    Write-Host '  どの入力メソッドも使えなくなったときは、Win+Space で入力メソッドを選び直すか、Win+R で ctfmon を実行してください。'
    return 2
}

# 登録を消す。消えなければ、例外にする。
function Invoke-Unregister {
    $reg = Get-KinaMociRegistration
    if (-not ($reg.Com -or $reg.Tip)) {
        Write-Host '登録されていません。'
        return
    }
    if ($reg.DllExists) {
        $code = Invoke-Regsvr32 $reg.DllPath -Unregister
        if ($code -ne 0) {
            Write-Host "regsvr32 /u が失敗しました(終了コード $code): $($reg.DllPath)。残っているキーを、直接消します。" -ForegroundColor Yellow
        } else {
            Write-Host "登録を消しました: $($reg.DllPath)"
        }
    } else {
        Write-Host "登録されている DLL が見つかりません($($reg.DllPath))。キーを直接消します。" -ForegroundColor Yellow
    }
    # 消えなかったものを、COM のクラスと TSF の入力メソッドで別々に、直接消す(片方だけ残っていても消せる)
    foreach ($k in @("HKLM:\SOFTWARE\Microsoft\CTF\TIP\$ClsidKinaMoci", "HKLM:\SOFTWARE\Classes\CLSID\$ClsidKinaMoci")) {
        if (Test-Path $k) {
            try { Remove-Item $k -Recurse -Force -ErrorAction Stop; Write-Host "キーを消しました: $k" }
            catch { Write-Host "キーを消せませんでした: $k ($_)" -ForegroundColor Red }
        }
    }
    $left = Get-KinaMociRegistration
    if ($left.Com -or $left.Tip) {
        $names = @()
        if ($left.Com) { $names += 'COM のクラス(HKLM\SOFTWARE\Classes\CLSID)' }
        if ($left.Tip) { $names += 'TSF の入力メソッド(HKLM\SOFTWARE\Microsoft\CTF\TIP)' }
        Write-RecoveryHint
        throw "登録が残っています: $($names -join '、')。サインアウトして、もう一度実行してください。"
    }
    Write-Host '登録は、残っていません。' -ForegroundColor Green
}

# サーバーを止めるための ctl(登録を消すと、場所が分からなくなるので、先に探しておく)
$ctl = $null
try {
    if (-not $Elevated) {
        $ctl = Find-KinaMociCtl
        # 事前の確認は、使っている本人のプロセスで行う(昇格した側の HKCU は、別の管理者のものになりうる)
        $reg = Get-KinaMociRegistration
        if (($reg.Com -or $reg.Tip) -and -not $Force -and (Get-OtherJapaneseImeCount) -eq 0) {
            Write-Host '止めました(何も変更していません): KinaMoci 以外に、使える日本語の入力メソッドがありません。' -ForegroundColor Red
            Write-Host '  解除すると、どの入力メソッドも使えなくなるおそれがあります。'
            Write-Host '  先に、Microsoft IME を足してください(「設定 > 時刻と言語 > 言語と地域 > 日本語 > 言語のオプション > キーボードの追加」、'
            Write-Host '  または、スタートメニューの「KinaMoci の復旧」の段 2)。承知のうえで進めるときは、-Force を付けてください。'
            Write-Host '  KinaMoci を止めるだけなら、%LOCALAPPDATA%\KinaMoci\disable というファイルを作ります(docs\recovery.md)。'
            Exit-Script 1
        }
    }
    if (-not (Test-Admin)) {
        Write-Host '管理者権限が必要です。昇格して、もう一度実行します...'
        $argList = @('-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', "`"$PSCommandPath`"", '-Elevated')
        if ($Clean) { $argList += '-Clean' }
        if ($Force) { $argList += '-Force' }
        # -Clean は、サーバーの実行ファイルを消すので、先に止める(動いたままだと、消せない)
        if ($Clean) { Stop-ServerSide }
        $child = Start-Process powershell -Verb RunAs -ArgumentList $argList -Wait -PassThru
        if ($child.ExitCode -ne 0) { Exit-Script $child.ExitCode }
        Remove-ServerSide
        # 解除の後の確認は、昇格する前の、使っている本人のプロセスで行う
        if ((Invoke-PostCheck) -ne 0) { Write-RecoveryHint; Exit-Script 2 }
        Exit-Script 0
    }

    if (-not $Elevated -and $Clean) { Stop-ServerSide }
    Invoke-Unregister
    try { if ((Remove-ServerTasks) -gt 0) { Write-Host 'ログオンのときの起動を外しました(タスクスケジューラの \KinaMoci\)。' } }
    catch { Write-Host "ログオンのときの起動のタスクを消せませんでした: $_(タスクスケジューラの KinaMoci フォルダから消してください)" -ForegroundColor Yellow }

    if ($Clean) {
        try { Remove-StartMenuShortcuts }
        catch { Write-Host "スタートメニューのショートカットを消せませんでした: $_" -ForegroundColor Yellow }
        $left = Remove-InstallFiles
        try { if (Remove-UninstallEntry) { Write-Host '「アプリと機能」の項目を消しました。' } }
        catch { Write-Host "「アプリと機能」の項目を消せませんでした: $_" -ForegroundColor Yellow }
        foreach ($p in $left) { Write-Host "使用中のため残しました: $p(サインアウトか再起動のあとで、手で消せます)" -ForegroundColor Yellow }
    }
    if (-not $Elevated) {
        Remove-ServerSide
        if ((Invoke-PostCheck) -ne 0) { Write-RecoveryHint; Exit-Script 2 }
    }
    Wait-Enter
    Exit-Script 0
}
catch {
    Write-Host "失敗しました: $_" -ForegroundColor Red
    Write-Host $_.ScriptStackTrace
    Wait-Enter
    Exit-Script 1
}
