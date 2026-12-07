# KinaMoci の入力メソッドのせいで、入力できなくなったときの復旧。単独で動く(リポジトリ・DLL・サーバーがなくても動く)。
#
# 使い方:
#   scripts\windows\recover.ps1                 # 状態を調べて表示するだけ(何も変更しない)。そのあと、実行する段を尋ねる(Enter だけなら、何もしない)
#   scripts\windows\recover.ps1 -NoPrompt       # 表示だけで終わる(尋ねない)
#   scripts\windows\recover.ps1 -Step 1,2       # 指定した段を実行する(段ごとに、実行してよいかを尋ねる。-Yes で尋ねない)
#
# 段(軽い順。打てるようになったら、そこで止める):
#   1  緊急停止のファイルを作り、サーバーを止め、自動起動を外す(管理者権限は不要)
#   2  Microsoft IME を、日本語の言語リストに足して、既定にする(管理者権限は不要。変更の前に、いまの設定を退避する)
#   3  ctfmon(入力の仕組みの常駐プロセス)を起動し直す(管理者権限は不要)
#   4  KinaMoci の登録を消す(管理者権限が必要。足りなければ、昇格し直す)
#
# 段 4 は、ほかに使える日本語の入力メソッドがないと、止まる(-Force で、承知のうえで進める)。
# 手順の説明は docs\recovery.md。
#
# 注意: このファイルは「BOM 付きの UTF-8」で保存すること(install.ps1 の説明を参照)。
param(
    # 実行する段(例: -Step 1,2。cmd や -File 経由でも、カンマ区切りの文字列として読めるようにしてある)
    [string[]]$Step,
    # 段を実行してよいかを、尋ねない
    [switch]$Yes,
    # 表示のあと、実行する段を尋ねない
    [switch]$NoPrompt,
    # 段 4 の、「ほかの入力メソッドがあるか」の確認を飛ばす
    [switch]$Force,
    # 段 4 で、昇格し直した側のウィンドウで動いているとき(確認は、昇格する前に済んでいる。終わったら Enter を待つ)
    [switch]$Elevated
)
$ErrorActionPreference = 'Continue'

$ClsidKinaMoci = '{2CAD496E-FA02-4ADF-997C-75CF3CB88486}'
$MsImeClsid = '{03B5835F-F03C-411B-9CE2-AA23E1171E36}'
$MsImeProfile = '{A76C93D9-5523-4E90-AAFA-4DB112F9AC76}'
$MsImeTip = "0411:$MsImeClsid$MsImeProfile"
$KeyboardCategory = '{34745C63-B2F0-4784-8B67-5E12C8701A31}'
$UserProfileKey = 'HKCU:\Control Panel\International\User Profile'

function Test-Admin {
    $principal = New-Object Security.Principal.WindowsPrincipal([Security.Principal.WindowsIdentity]::GetCurrent())
    return $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
}

function Get-ImeName([string]$clsid) {
    if ($clsid -eq $ClsidKinaMoci) { return 'KinaMoci' }
    if ($clsid -eq $MsImeClsid) { return 'Microsoft IME' }
    if ($clsid -eq '{00000000-0000-0000-0000-000000000000}') { return 'キーボードレイアウト' }
    return '不明(別の入力メソッド)'
}

# このユーザーの日本語の言語リストにある、入力メソッド(0411:{クラス ID}{プロファイル ID} の形)。
function Get-JapaneseTips {
    $tips = @()
    Get-ChildItem $UserProfileKey -ErrorAction SilentlyContinue | Where-Object { $_.PSChildName -like 'ja*' } | ForEach-Object {
        foreach ($n in $_.GetValueNames()) {
            if ($n -match '^[0-9A-Fa-f]{4}:\{') { $tips += $n }
        }
    }
    return $tips
}

# KinaMoci 以外に、日本語の言語リストにある入力メソッドがあるか。
function Test-OtherJapaneseIme {
    $others = @(Get-JapaneseTips | Where-Object { $_ -notlike "*$ClsidKinaMoci*" })
    return ($others.Count -gt 0)
}

# 日本語で、いま選択中と記録されているクラス ID と、プロファイル ID。なければ $null。
function Get-SelectedIme {
    $key = "HKCU:\Software\Microsoft\CTF\Assemblies\0x00000411\$KeyboardCategory"
    $a = Get-ItemProperty $key -ErrorAction SilentlyContinue
    if (-not $a -or -not $a.Default) { return $null }
    return [pscustomobject]@{ Clsid = "$($a.Default)"; Profile = "$($a.Profile)" }
}

function Get-OurServers {
    $session = (Get-Process -Id $PID).SessionId
    $root = Join-Path $env:ProgramFiles 'KinaMoci'
    return @(Get-Process -Name 'kinamoci-server' -ErrorAction SilentlyContinue | Where-Object {
        $_.SessionId -eq $session -and $_.Path -and ($_.Path -like "$root\*")
    })
}

function Show-Report {
    Write-Host '== 状態(調べるだけ。何も変更していません)'
    $tips = @(Get-JapaneseTips)
    Write-Host '  日本語の言語リストにある入力メソッド:'
    if ($tips.Count -eq 0) { Write-Host '    (なし)' }
    foreach ($t in $tips) {
        $clsid = if ($t -match '^[0-9A-Fa-f]{4}:(\{[0-9A-Fa-f-]{36}\})') { $Matches[1] } else { '' }
        Write-Host "    $t  ← $(Get-ImeName $clsid)"
    }
    $hasOther = Test-OtherJapaneseIme
    Write-Host "  KinaMoci 以外に使える入力メソッド: $(if ($hasOther) { 'あり' } else { 'なし' })"

    $sel = Get-SelectedIme
    if ($sel) {
        $registered = ($sel.Clsid -eq '{00000000-0000-0000-0000-000000000000}') -or (Test-Path "HKLM:\SOFTWARE\Microsoft\CTF\TIP\$($sel.Clsid)")
        Write-Host "  選択中の記録: $($sel.Clsid) $($sel.Profile)  ← $(Get-ImeName $sel.Clsid)$(if ($registered) { '' } else { '(登録されていない)' })"
    } else {
        Write-Host '  選択中の記録: なし'
    }

    $com = Test-Path "HKLM:\SOFTWARE\Classes\CLSID\$ClsidKinaMoci"
    $tip = Test-Path "HKLM:\SOFTWARE\Microsoft\CTF\TIP\$ClsidKinaMoci"
    $dll = (Get-ItemProperty "HKLM:\SOFTWARE\Classes\CLSID\$ClsidKinaMoci\InprocServer32" -ErrorAction SilentlyContinue).'(default)'
    Write-Host "  KinaMoci の登録: COM のクラス=$(if ($com) { 'あり' } else { 'なし' }) / TSF の入力メソッド=$(if ($tip) { 'あり' } else { 'なし' })"
    if ($dll) { Write-Host "    DLL: $dll $(if (Test-Path -LiteralPath $dll) { '' } else { '(ファイルがない)' })" }

    $disable = Join-Path $env:LOCALAPPDATA 'KinaMoci\disable'
    $disableMachine = Join-Path $env:ProgramFiles 'KinaMoci\disable'
    Write-Host "  緊急停止のファイル: 本人用=$(if (Test-Path $disable) { 'あり' } else { 'なし' }) / 全員用(Program Files)=$(if (Test-Path $disableMachine) { 'あり' } else { 'なし' })"
    $servers = @(Get-OurServers)
    Write-Host "  サーバー(インストールしたもの)のプロセス: $(if ($servers.Count -gt 0) { "$($servers.Count) 個" } else { 'なし' })"
    $run = Get-ItemProperty 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run' -ErrorAction SilentlyContinue
    $runNames = @()
    if ($run) { $runNames = @($run.PSObject.Properties | Where-Object { $_.Name -notlike 'PS*' -and "$($_.Value)" -like '*kinamoci-server*' } | ForEach-Object { $_.Name }) }
    Write-Host "  サーバーの自動起動(HKCU の Run): $(if ($runNames.Count -gt 0) { $runNames -join '、' } else { 'なし' })"
    $tasks = @(Get-ScheduledTask -TaskPath '\KinaMoci\' -ErrorAction SilentlyContinue)
    Write-Host "  サーバーの自動起動(タスクスケジューラの \KinaMoci\): $(if ($tasks.Count -gt 0) { ($tasks | ForEach-Object { "$($_.TaskName)($($_.State))" }) -join '、' } else { 'なし' })"
    $ctf = @(Get-Process -Name ctfmon -ErrorAction SilentlyContinue | Where-Object { $_.SessionId -eq (Get-Process -Id $PID).SessionId })
    Write-Host "  ctfmon: $(if ($ctf.Count -gt 0) { '動いている' } else { '動いていない' })"

    Write-Host '  --- 目安'
    if ($com -or $tip) {
        if (-not $hasOther) { Write-Host '  ・KinaMoci が登録されていて、ほかに使える入力メソッドがありません。まず段 2 を実行してください。' }
        elseif ($sel -and $sel.Clsid -eq $ClsidKinaMoci) { Write-Host '  ・KinaMoci が選ばれています。Win+Space で別の入力メソッドを選べないときは、段 1・2 を実行してください。' }
    }
    if ($sel -and $sel.Clsid -ne '{00000000-0000-0000-0000-000000000000}' -and -not (Test-Path "HKLM:\SOFTWARE\Microsoft\CTF\TIP\$($sel.Clsid)")) {
        Write-Host '  ・選択中の記録が、登録されていない入力メソッドを指しています。段 2 のあと、Win+Space で選び直すか、サインアウトしてください。'
    }
    Write-Host '  ・打てなくなったら、軽い段(1 → 2 → 3)から順に試し、打てたら止めます。段 4 は、最後です。'
}

# 管理用パイプに、Hello と Shutdown を送って、サーバーを止める。答えが来なければ、2 秒で諦める(固まったサーバーのとき)。
function Send-ServerShutdown([string]$PipeName) {
    $pipe = $null
    try {
        $pipe = New-Object System.IO.Pipes.NamedPipeClientStream('.', $PipeName, [System.IO.Pipes.PipeDirection]::InOut)
        $pipe.Connect(1000)
        $messages = @(
            '{"id":1,"method":"Hello","params":{"protocol":1,"client":"recover.ps1","client_version":"0"}}',
            '{"id":2,"method":"Shutdown"}'
        )
        foreach ($json in $messages) {
            $body = [Text.Encoding]::UTF8.GetBytes($json)
            $head = [BitConverter]::GetBytes([int32]$body.Length)
            $pipe.Write($head, 0, 4)
            $pipe.Write($body, 0, $body.Length)
            $pipe.Flush()
            # 応答(4 バイトの長さ + 本文)を読み捨てる
            $buf = New-Object byte[] 4
            $task = $pipe.ReadAsync($buf, 0, 4)
            if (-not $task.Wait(2000)) { return $false }
            $len = [BitConverter]::ToInt32($buf, 0)
            if ($len -lt 0 -or $len -gt 1048576) { return $false }
            $got = 0
            while ($got -lt $len) {
                $chunk = New-Object byte[] ($len - $got)
                $task = $pipe.ReadAsync($chunk, 0, $chunk.Length)
                if (-not $task.Wait(2000)) { return $false }
                if ($task.Result -le 0) { break }
                $got += $task.Result
            }
        }
        return $true
    } catch {
        return $false
    } finally {
        if ($pipe) { $pipe.Dispose() }
    }
}

function Confirm-Step([string]$text) {
    if ($Yes) { return $true }
    $answer = Read-Host "$text [y/N]"
    return ($answer -match '^(y|yes)$')
}

function Invoke-Step1 {
    Write-Host '--- 段 1: 緊急停止のファイルを作り、サーバーを止め、自動起動を外す'
    $dir = Join-Path $env:LOCALAPPDATA 'KinaMoci'
    New-Item -ItemType Directory -Force $dir | Out-Null
    $disable = Join-Path $dir 'disable'
    if (-not (Test-Path $disable)) { Set-Content -Path $disable -Value 'created by recover.ps1' -Encoding ASCII }
    Write-Host "  緊急停止のファイルを作りました: %LOCALAPPDATA%\KinaMoci\disable(アプリで KinaMoci を選び直すか、アプリを開き直すと、効きます。消せば、元に戻ります)"
    # スタートメニューの検索窓などの AppContainer のアプリは、本人用のファイルを見ない。全員用(管理者だけが作れる)を見る
    $disableMachine = Join-Path $env:ProgramFiles 'KinaMoci\disable'
    if (Test-Admin) {
        New-Item -ItemType Directory -Force (Split-Path $disableMachine) | Out-Null
        if (-not (Test-Path $disableMachine)) { Set-Content -Path $disableMachine -Value 'created by recover.ps1' -Encoding ASCII }
        Write-Host "  全員用の緊急停止のファイルも作りました: $disableMachine(検索窓などのストアアプリにも効きます。消せば、元に戻ります)"
    } else {
        Write-Host '  ※ 管理者ではないので、全員用(%ProgramFiles%\KinaMoci\disable)は作っていません。スタートメニューの検索窓などでは、本人用のファイルは効きません。止めたいときは、管理者で、もう一度実行してください' -ForegroundColor Yellow
    }

    $runKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
    $run = Get-ItemProperty $runKey -ErrorAction SilentlyContinue
    if ($run) {
        foreach ($prop in @($run.PSObject.Properties)) {
            if ($prop.Name -notlike 'PS*' -and "$($prop.Value)" -like '*kinamoci-server*') {
                Remove-ItemProperty -Path $runKey -Name $prop.Name -ErrorAction SilentlyContinue
                Write-Host "  自動起動を外しました: $($prop.Name)"
            }
        }
    }

    $sid = [Security.Principal.WindowsIdentity]::GetCurrent().User.Value
    $task = Get-ScheduledTask -TaskPath '\KinaMoci\' -TaskName "Server-$sid" -ErrorAction SilentlyContinue
    if ($task) {
        try {
            Disable-ScheduledTask -TaskPath '\KinaMoci\' -TaskName "Server-$sid" -ErrorAction Stop | Out-Null
            Write-Host '  自動起動のタスクを、無効にしました(タスクスケジューラの \KinaMoci\。有効にすれば、元に戻ります)'
        }
        catch { Write-Host "  自動起動のタスクを、無効にできませんでした: $_(管理者で、もう一度実行してください)" -ForegroundColor Yellow }
    }
    if (Send-ServerShutdown "kinamoci-$sid-control") { Write-Host '  サーバーに、終了を頼みました' }
    Start-Sleep -Seconds 2
    foreach ($p in @(Get-OurServers)) {
        try { Stop-Process -Id $p.Id -Force -ErrorAction Stop; Write-Host "  サーバーを終了させました(pid $($p.Id))" }
        catch { Write-Host "  サーバーを終了できませんでした(pid $($p.Id)): $_" -ForegroundColor Yellow }
    }
}

function Invoke-Step2 {
    Write-Host '--- 段 2: Microsoft IME を、日本語の言語リストに足して、既定にする'
    # 変更の前に、いまの設定を退避する(個人の設定が入る。この PC の中だけに置く。ログや報告に貼らない)
    $backup = Join-Path $env:LOCALAPPDATA 'KinaMoci\recover-backup'
    $stamp = Get-Date -Format 'yyyyMMdd-HHmmss'
    New-Item -ItemType Directory -Force $backup | Out-Null
    $sel = Get-SelectedIme
    [pscustomobject]@{
        taken = $stamp
        japaneseTips = @(Get-JapaneseTips)
        selected = $sel
    } | ConvertTo-Json | Set-Content -Path (Join-Path $backup "$stamp.json") -Encoding UTF8
    & reg.exe export 'HKCU\Control Panel\International\User Profile' (Join-Path $backup "$stamp-user-profile.reg") /y | Out-Null
    & reg.exe export 'HKCU\Software\Microsoft\CTF\Assemblies' (Join-Path $backup "$stamp-assemblies.reg") /y | Out-Null
    Write-Host "  いまの設定を退避しました: %LOCALAPPDATA%\KinaMoci\recover-backup\$stamp*"

    if (-not (Get-Command Get-WinUserLanguageList -ErrorAction SilentlyContinue)) {
        Write-Host '  この PowerShell では、言語リストを変えられません。Windows PowerShell(powershell.exe)で、もう一度実行するか、' -ForegroundColor Yellow
        Write-Host '  「設定 > 時刻と言語 > 言語と地域 > 日本語 > 言語のオプション > キーボードの追加」で、Microsoft IME を足してください。' -ForegroundColor Yellow
        return
    }
    try {
        $list = Get-WinUserLanguageList
        $ja = $list | Where-Object { $_.LanguageTag -like 'ja*' } | Select-Object -First 1
        if (-not $ja) {
            $added = New-WinUserLanguageList -Language 'ja-JP'
            $list.Add($added[0])
            $ja = $list | Where-Object { $_.LanguageTag -like 'ja*' } | Select-Object -First 1
            Write-Host '  日本語が言語リストになかったので、足しました'
        }
        if ($ja.InputMethodTips -notcontains $MsImeTip) {
            $ja.InputMethodTips.Add($MsImeTip)
            Write-Host '  Microsoft IME を、日本語に足しました'
        } else {
            Write-Host '  Microsoft IME は、すでに日本語の言語リストにあります'
        }
        Set-WinUserLanguageList $list -Force
        Set-WinDefaultInputMethodOverride -InputTip $MsImeTip
        Write-Host '  既定の入力メソッドを、Microsoft IME にしました'
        Write-Host '  Win+Space で「日本語 - Microsoft IME」を選んでください。出ないときは、サインアウトして、入り直してください。'
    } catch {
        Write-Host "  失敗しました: $_" -ForegroundColor Red
        Write-Host '  「設定 > 時刻と言語 > 言語と地域 > 日本語 > 言語のオプション > キーボードの追加」で、Microsoft IME を足してください。'
    }
}

function Invoke-Step3 {
    Write-Host '--- 段 3: ctfmon を起動し直す'
    $session = (Get-Process -Id $PID).SessionId
    foreach ($p in @(Get-Process -Name ctfmon -ErrorAction SilentlyContinue | Where-Object { $_.SessionId -eq $session })) {
        try { Stop-Process -Id $p.Id -Force -ErrorAction Stop; Write-Host "  ctfmon を終了させました(pid $($p.Id))" }
        catch { Write-Host "  ctfmon を終了できませんでした(pid $($p.Id)): $_" -ForegroundColor Yellow }
    }
    Start-Sleep -Seconds 1
    if (-not (Get-Process -Name ctfmon -ErrorAction SilentlyContinue | Where-Object { $_.SessionId -eq $session })) {
        Start-Process ctfmon.exe
    }
    Write-Host '  ctfmon を起動しました。直らなければ、サインアウトして、入り直してください。'
}

function Invoke-Step4 {
    Write-Host '--- 段 4: KinaMoci の登録を消す'
    if (-not $Elevated) {
        # 確認は、昇格する前の、使っている本人のプロセスで行う(昇格した側の HKCU は、管理者のものになりうる)
        if (-not (Test-OtherJapaneseIme)) {
            if (-not $Force) {
                Write-Host '  止めました: KinaMoci 以外に使える日本語の入力メソッドがありません。解除すると、入力できなくなるおそれがあります。' -ForegroundColor Red
                Write-Host '  先に段 2 を実行してください。承知のうえで進めるときは、-Force を付けてください。'
                return
            }
            Write-Host '  -Force: ほかの入力メソッドがないまま、進めます' -ForegroundColor Yellow
        }
    }
    if (-not (Test-Admin)) {
        Write-Host '  管理者権限が必要です。昇格して、もう一度実行します...'
        $argList = @('-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', "`"$PSCommandPath`"", '-Step', '4', '-Yes', '-Elevated')
        $child = Start-Process powershell -Verb RunAs -ArgumentList $argList -Wait -PassThru
        if ($child.ExitCode -ne 0) { Write-Host "  昇格した側が、失敗で終わりました(終了コード $($child.ExitCode))" -ForegroundColor Red }
        return
    }

    $clsidKey = "HKLM:\SOFTWARE\Classes\CLSID\$ClsidKinaMoci"
    $tipKey = "HKLM:\SOFTWARE\Microsoft\CTF\TIP\$ClsidKinaMoci"
    $dll = (Get-ItemProperty "$clsidKey\InprocServer32" -ErrorAction SilentlyContinue).'(default)'
    if ($dll -and (Test-Path -LiteralPath $dll)) {
        $p = Start-Process regsvr32 -ArgumentList '/s', '/u', "`"$dll`"" -Wait -PassThru
        if ($p.ExitCode -ne 0) { Write-Host "  regsvr32 /u が失敗しました(終了コード $($p.ExitCode))。残りは、キーを直接消します。" -ForegroundColor Yellow }
        else { Write-Host "  登録を消しました: $dll" }
    } else {
        Write-Host '  登録された DLL のファイルが見つかりません。キーを直接消します。'
    }
    # regsvr32 で消えなかったものを、直接消す(DLL がなくても消せる)
    foreach ($k in @($tipKey, $clsidKey)) {
        if (Test-Path $k) {
            try { Remove-Item $k -Recurse -Force -ErrorAction Stop; Write-Host "  キーを消しました: $k" }
            catch { Write-Host "  キーを消せませんでした: $k ($_)" -ForegroundColor Red }
        }
    }
    $left = @($clsidKey, $tipKey | Where-Object { Test-Path $_ })
    if ($left.Count -gt 0) {
        Write-Host '  まだ残っています。サインアウトして、もう一度実行してください。' -ForegroundColor Red
        $script:Failed = $true
    } else {
        Write-Host '  KinaMoci の登録は、残っていません。' -ForegroundColor Green
    }
}

# dot-source(`. .\recover.ps1`)されたときは、関数を読み込むだけで、何もしない
if ($MyInvocation.InvocationName -eq '.') { return }

$script:Failed = $false
try {
    if (-not $Elevated) { Show-Report }

    $steps = @(($Step -join ',') -split '[,\s]+' | Where-Object { $_ -match '^[1-4]$' } | ForEach-Object { [int]$_ } | Sort-Object -Unique)
    if ($steps.Count -eq 0 -and -not $NoPrompt -and -not $Elevated) {
        Write-Host ''
        try {
            $answer = Read-Host '実行する段の番号を入れてください(例: 1,2)。何も入れずに Enter を押すと、何もせずに終わります'
            $steps = @(($answer -split '[,\s]+') | Where-Object { $_ -match '^[1-4]$' } | ForEach-Object { [int]$_ } | Sort-Object -Unique)
        } catch { $steps = @() }
    }
    foreach ($n in $steps) {
        if (-not (Confirm-Step "段 $n を実行します。よいですか?")) { Write-Host "段 $n は、実行しませんでした"; continue }
        switch ($n) {
            1 { Invoke-Step1 }
            2 { Invoke-Step2 }
            3 { Invoke-Step3 }
            4 { Invoke-Step4 }
        }
    }
    if ($steps.Count -gt 0 -and -not $Elevated) {
        Write-Host ''
        Write-Host '== 実行後の状態'
        Show-Report
        Write-Host ''
        Write-Host '打てるようになったか、メモ帳などで確かめてください。まだなら、次の段へ進みます。'
    }
    if ($Elevated) { Read-Host '結果を読んだら、Enter を押すと閉じます' | Out-Null }
    if ($script:Failed) { exit 1 }
}
catch {
    Write-Host "失敗しました: $_" -ForegroundColor Red
    Write-Host $_.ScriptStackTrace
    if ($Elevated) { Read-Host '結果を読んだら、Enter を押すと閉じます' | Out-Null }
    exit 1
}
