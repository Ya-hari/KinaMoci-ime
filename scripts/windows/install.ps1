# KinaMoci の入力メソッド(kinamoci_tsf.dll)を、この PC に登録する。管理者権限が必要(足りなければ、昇格し直す)。
#
# 使い方:
#   scripts\windows\install.ps1                       # target\release\kinamoci_tsf.dll を登録
#   scripts\windows\install.ps1 -Dll C:\path\to.dll   # 別の DLL を登録
#   scripts\windows\install.ps1 -AllowNoMicrosoftIme  # Microsoft IME が言語リストになくても、登録する(使い捨ての環境用)
# 登録のあとは、scripts\windows\status.ps1 で、登録の状態を確かめられる。
#
# DLL は、中身のハッシュ名のフォルダ(%ProgramFiles%\KinaMoci\<ハッシュ>\)にコピーしてから登録する。
# 使用中の DLL は上書きできないが、作り直すたびに別のフォルダになるので、アプリを閉じなくても登録し直せる。
# 登録すると、「キーボードの追加」の一覧と Win+Space に、「日本語 - KinaMoci」が出る。既定の入力メソッドは変えない。
#
# 入力できなくならないための決まり:
#  - 始める前に(昇格する前の、使っている本人のプロセスで)、Microsoft IME が日本語の言語リストにあるかを確かめる。
#    なければ、何も変更せずに止まる(戻り先がないと、解除したときに、どの入力メソッドも使えなくなるおそれがあるため)
#  - 更新のとき、古い登録を先に消さない(クラス ID が同じなので、上書きで足りる)。登録に失敗したら、
#    更新なら古い DLL を登録し直し、初めての登録なら、途中までの登録とコピーしたフォルダを消す
#  - 「成功」の判定は、COM のクラス・DLL のパス・TSF の入力メソッド・プロファイル・カテゴリが、全部そろっていること
#
# 注意: このファイルは「BOM 付きの UTF-8」で保存すること。BOM がないと、Windows PowerShell 5.1(powershell.exe)が
# 日本語を旧コードとして読んで、構文エラーになる(昇格し直すときは、5.1 で動く)。
param(
    [string]$Dll = (Join-Path $PSScriptRoot '..\..\target\release\kinamoci_tsf.dll'),
    # Microsoft IME が日本語の言語リストになくても、登録する
    [switch]$AllowNoMicrosoftIme,
    # 昇格し直した側のウィンドウで動いているとき(終わったときに、結果が読めるよう、Enter を待つ。事前の確認は、昇格の前に済んでいる)
    [switch]$Elevated
)
$ErrorActionPreference = 'Stop'
. "$PSScriptRoot\common.ps1"

function Wait-Enter {
    if ($Elevated) { Read-Host '結果を読んだら、Enter を押すと閉じます' | Out-Null }
}

try {
    if (-not $Elevated) {
        # 事前の確認は、使っている本人のプロセスで行う(昇格した側の HKCU は、別の管理者のものになりうる)
        if (-not (Test-Path -LiteralPath $Dll)) { throw "DLL が見つかりません: $Dll(先に cargo build --release -p kinamoci-tsf を実行してください)" }
        if (-not $AllowNoMicrosoftIme -and -not (Test-MicrosoftImeAvailable)) {
            Write-Host '止めました(何も変更していません): Microsoft IME が、日本語の言語リストにありません。' -ForegroundColor Red
            Write-Host '  KinaMoci を解除したあとの戻り先がなくなり、どの入力メソッドも使えなくなるおそれがあります。'
            Write-Host '  「設定 > 時刻と言語 > 言語と地域 > 日本語 > 言語のオプション > キーボードの追加」で、Microsoft IME を足してから、もう一度実行してください。'
            Write-Host '  承知のうえで進めるときは、-AllowNoMicrosoftIme を付けてください。'
            exit 1
        }
    }
    if (-not (Test-Admin)) {
        Write-Host '管理者権限が必要です。昇格して、もう一度実行します...'
        # 引数は、空白を含むパス(例: C:\Users\SHO TAKAHASHI\...)で分かれないよう、引用符で囲む
        $argList = @('-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', "`"$PSCommandPath`"", '-Dll', "`"$((Resolve-Path $Dll).Path)`"", '-Elevated')
        if ($AllowNoMicrosoftIme) { $argList += '-AllowNoMicrosoftIme' }
        $child = Start-Process powershell -Verb RunAs -ArgumentList $argList -Wait -PassThru
        exit $child.ExitCode
    }

    $Dll = (Resolve-Path $Dll).Path
    $hash = (Get-FileHash $Dll -Algorithm SHA256).Hash.Substring(0, 12).ToLower()
    $dest = Join-Path $env:ProgramFiles "KinaMoci\$hash"
    $createdDest = -not (Test-Path $dest)
    $target = Join-Path $dest 'kinamoci_tsf.dll'

    # 始める前の登録の状態(失敗したときに戻すため)
    $before = Get-KinaMociRegistration
    $hadRegistration = [bool]($before.Com -or $before.Tip)
    $oldDll = if ($before.DllExists) { $before.DllPath } else { $null }

    New-Item -ItemType Directory -Force $dest | Out-Null
    try {
        Copy-Item $Dll $target -Force
    } catch {
        if ($createdDest) { Remove-Item $dest -Recurse -Force -ErrorAction SilentlyContinue }
        throw "DLL をコピーできませんでした(使用中のおそれ。登録は、何も変更していません): $_"
    }
    Write-Host "DLL をコピーしました: $target"

    # 古い DLL の登録は、先に消さない(同じクラス ID に、新しい DLL のパスを上書きする)
    $code = Invoke-Regsvr32 $target
    $problem = $null
    if ($code -ne 0) {
        $problem = "regsvr32 が失敗しました(終了コード $code)。ログ: %LOCALAPPDATA%\KinaMoci\log\tsf.log"
    } elseif (-not (Test-RegistrationComplete $target)) {
        $missing = @(Get-RegistrationProblems)
        $detail = if ($missing.Count -gt 0) { "見つからない登録: $($missing -join '、')" } else { '登録が、別の DLL を指しています' }
        $problem = "regsvr32 は成功と答えましたが、登録が全部そろっていません。$detail"
    }

    if ($problem) {
        Write-Host $problem -ForegroundColor Red
        Write-Host '登録に失敗したので、元の状態に戻します...' -ForegroundColor Yellow
        $unrecovered = $false
        if ($oldDll) {
            $c = Invoke-Regsvr32 $oldDll
            if ($c -eq 0 -and (Test-RegistrationComplete $oldDll)) {
                Write-Host "元の登録に戻しました: $oldDll" -ForegroundColor Green
            } else {
                Write-Host "元の登録に戻せませんでした(終了コード $c): $oldDll" -ForegroundColor Red
                $unrecovered = $true
            }
        } elseif (-not $hadRegistration) {
            # 初めての登録: 途中まで書かれたものを消す
            [void](Invoke-Regsvr32 $target -Unregister)
            foreach ($k in @("HKLM:\SOFTWARE\Microsoft\CTF\TIP\$ClsidKinaMoci", "HKLM:\SOFTWARE\Classes\CLSID\$ClsidKinaMoci")) {
                if (Test-Path $k) { Remove-Item $k -Recurse -Force -ErrorAction SilentlyContinue }
            }
            if ($createdDest) { Remove-Item $dest -Recurse -Force -ErrorAction SilentlyContinue }
            $left = Get-KinaMociRegistration
            if ($left.Com -or $left.Tip) {
                Write-Host '途中までの登録が、残っています。' -ForegroundColor Red
                $unrecovered = $true
            } else {
                Write-Host '途中までの登録を消しました(何も登録されていない状態です)。' -ForegroundColor Green
            }
        } else {
            Write-Host '古い登録がありましたが、その DLL のファイルが見つからないので、戻せません。' -ForegroundColor Red
            $unrecovered = $true
        }
        if ($unrecovered) { Write-RecoveryHint }
        throw $problem
    }

    Write-Host "登録しました: $target" -ForegroundColor Green
    Write-Host '「設定 > 時刻と言語 > 言語と地域 > 日本語 > キーボードの追加」か、Win+Space で、「日本語 - KinaMoci」を選びます。'
    Write-Host '元に戻すには、Win+Space で元の入力メソッド(Microsoft IME など)を選ぶか、uninstall.ps1 を実行します。状態は status.ps1 で確かめられます。'
    Write-Host '入力できなくなったときは、scripts\windows\recover.cmd(手順は docs\recovery.md)。'
    Wait-Enter
}
catch {
    Write-Host "失敗しました: $_" -ForegroundColor Red
    Write-Host $_.ScriptStackTrace
    Wait-Enter
    exit 1
}
