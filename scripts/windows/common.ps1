# install.ps1・uninstall.ps1・status.ps1 が、dot-source(`. "$PSScriptRoot\common.ps1"`)で使う、共通の定数と関数。
# 読み込むだけで、何も変更しない(登録や設定を、読むだけ)。recover.ps1 は、単独で動かすため、これを使わない。
#
# 注意: このファイルは「BOM 付きの UTF-8」で保存すること(install.ps1 の説明を参照)。

$ClsidKinaMoci = '{2CAD496E-FA02-4ADF-997C-75CF3CB88486}'
$ProfileKinaMoci = '{DC28E878-3788-4A7D-83BA-D5D24CA36B83}'
$LangId = '0x00000411'
$MsImeClsid = '{03B5835F-F03C-411B-9CE2-AA23E1171E36}'
$KeyboardCategory = '{34745C63-B2F0-4784-8B67-5E12C8701A31}'
$DisplayAttributeCategory = '{046B8C80-1647-40F7-9B21-B93B81AABC1B}'
# これがないと、AppContainer のアプリ(スタートメニューの検索窓など)で、KinaMoci が読み込まれない
$ImmersiveCategory = '{13A016DF-560B-46CD-947A-4C3AF1E0E35D}'
$UserProfileKey = 'HKCU:\Control Panel\International\User Profile'

function Test-Admin {
    $principal = New-Object Security.Principal.WindowsPrincipal([Security.Principal.WindowsIdentity]::GetCurrent())
    return $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
}

# このユーザーの、日本語の言語リストにある入力メソッド(0411:{クラス ID}{プロファイル ID} の形)。
function Get-JapaneseTips {
    $tips = @()
    Get-ChildItem $UserProfileKey -ErrorAction SilentlyContinue | Where-Object { $_.PSChildName -like 'ja*' } | ForEach-Object {
        foreach ($n in $_.GetValueNames()) {
            if ($n -match '^[0-9A-Fa-f]{4}:\{') { $tips += $n }
        }
    }
    return $tips
}

# 入力メソッド(0411:{クラス ID}{プロファイル ID})の、クラス ID。
function Get-TipClsid([string]$tip) {
    if ($tip -match '^[0-9A-Fa-f]{4}:(\{[0-9A-Fa-f-]{36}\})') { return $Matches[1] }
    return $null
}

# KinaMoci 以外に、日本語の言語リストにあって、登録(HKLM)も残っている入力メソッドの数。
function Get-OtherJapaneseImeCount {
    $count = 0
    foreach ($t in @(Get-JapaneseTips)) {
        $clsid = Get-TipClsid $t
        if ($clsid -and ($clsid -ne $ClsidKinaMoci) -and (Test-Path "HKLM:\SOFTWARE\Microsoft\CTF\TIP\$clsid")) { $count++ }
    }
    return $count
}

# Microsoft IME が、日本語の言語リストにあって、登録も残っているか。
function Test-MicrosoftImeAvailable {
    foreach ($t in @(Get-JapaneseTips)) {
        if ((Get-TipClsid $t) -eq $MsImeClsid -and (Test-Path "HKLM:\SOFTWARE\Microsoft\CTF\TIP\$MsImeClsid")) { return $true }
    }
    return $false
}

# KinaMoci の登録の状態(HKLM を読むだけ)。
#   Com / Tip: COM のクラス・TSF の入力メソッドのキーがあるか
#   DllPath: 登録された DLL のパス(なければ $null)。DllExists: そのファイルがあるか
#   Profile: 日本語のプロファイル。Categories: カテゴリ 2 つ(キーボード・表示属性)
#   Complete: 上がすべてそろっている(登録として使える)
function Get-KinaMociRegistration {
    $comKey = "HKLM:\SOFTWARE\Classes\CLSID\$ClsidKinaMoci"
    $tipKey = "HKLM:\SOFTWARE\Microsoft\CTF\TIP\$ClsidKinaMoci"
    $dll = (Get-ItemProperty "$comKey\InprocServer32" -ErrorAction SilentlyContinue).'(default)'
    $threading = (Get-ItemProperty "$comKey\InprocServer32" -ErrorAction SilentlyContinue).ThreadingModel
    $r = [ordered]@{
        Com        = (Test-Path $comKey)
        Tip        = (Test-Path $tipKey)
        DllPath    = $dll
        DllExists  = [bool]($dll -and (Test-Path -LiteralPath $dll))
        Threading  = $threading
        Profile    = (Test-Path "$tipKey\LanguageProfile\$LangId\$ProfileKinaMoci")
        Categories = ((Test-Path "$tipKey\Category\Category\$KeyboardCategory") -and (Test-Path "$tipKey\Category\Category\$DisplayAttributeCategory") -and (Test-Path "$tipKey\Category\Category\$ImmersiveCategory"))
    }
    $r.Complete = [bool]($r.Com -and $r.Tip -and $r.DllPath -and $r.Threading -eq 'Apartment' -and $r.Profile -and $r.Categories)
    return [pscustomobject]$r
}

# 登録が、指定した DLL を指していて、全部そろっているか。
function Test-RegistrationComplete([string]$dllPath) {
    $r = Get-KinaMociRegistration
    return [bool]($r.Complete -and ([string]::Equals($r.DllPath, $dllPath, [StringComparison]::OrdinalIgnoreCase)))
}

# 登録されている項目のうち、欠けているものの説明(そろっていれば、空)。
function Get-RegistrationProblems {
    $r = Get-KinaMociRegistration
    $p = @()
    if (-not $r.Com) { $p += 'COM のクラス(HKLM\SOFTWARE\Classes\CLSID)' }
    if (-not $r.Tip) { $p += 'TSF の入力メソッド(HKLM\SOFTWARE\Microsoft\CTF\TIP)' }
    if ($r.Com -and -not $r.DllPath) { $p += 'DLL のパス(InprocServer32)' }
    if ($r.Com -and $r.DllPath -and $r.Threading -ne 'Apartment') { $p += 'ThreadingModel(Apartment)' }
    if ($r.Tip -and -not $r.Profile) { $p += '日本語(0x0411)のプロファイル' }
    if ($r.Tip -and -not $r.Categories) { $p += 'カテゴリ(キーボードの入力メソッド・表示属性)' }
    return $p
}

# regsvr32 を動かして、終了コードを返す(出力の窓は出さない)。
function Invoke-Regsvr32([string]$dllPath, [switch]$Unregister) {
    $argList = @('/s')
    if ($Unregister) { $argList += '/u' }
    $argList += "`"$dllPath`""
    $p = Start-Process regsvr32 -ArgumentList $argList -Wait -PassThru
    return $p.ExitCode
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
# 復旧の案内(状態が悪いときに出す)。
function Write-RecoveryHint {
    # インストール先のスクリプトからは、隣の recovery フォルダにある
    $found = @('recover.cmd', '..\recovery\recover.cmd') | Where-Object { Test-Path (Join-Path $PSScriptRoot $_) }
    Write-Host '  復旧: Win+Space で別の入力メソッドを選ぶ / スタートメニューの「KinaMoci の復旧」か recover.cmd(まず、状態の表示だけが出る)/ 手順は docs\recovery.md' -ForegroundColor Yellow
    if (-not $found) { Write-Host '  (recover.cmd が見つかりません。展開した zip か、リポジトリの scripts\windows にあります)' }
}

# ---- インストーラー(setup.exe)への報告と、昇格 ----
# setup.exe は、このスクリプトを窓を出さずに動かし、出力の「##種類 値」の行を読んで、画面の文にする(packaging\kinamoci.iss)。
# 昇格した側の出力は、親に届かないので、インストール先のファイルに書き、親が読んで流す。
$ReportEnabled = $false
$ReportFile = $null

# 種類は STEP(段階)・DATA(辞書の何番目か)・LOG(記録の欄の 1 行)・WARN(注意)・ERROR(失敗の理由)。
# 値は ASCII だけ(コードと、必要ならファイル名)。画面の文は、受け取る側が付ける。
function Send-Report([string]$kind, [string]$code) {
    if (-not $script:ReportEnabled) { return }
    $line = "##$kind $code"
    if (-not $script:ReportFile) { Write-Host $line; return }
    $stream = New-Object IO.FileStream($script:ReportFile, [IO.FileMode]::Append, [IO.FileAccess]::Write, [IO.FileShare]::ReadWrite)
    try {
        $bytes = [Text.Encoding]::ASCII.GetBytes("$line`r`n")
        $stream.Write($bytes, 0, $bytes.Length)
    } finally { $stream.Dispose() }
}

# 書いている途中でも読めるように開いて、改行まで書けた行だけを返す。ファイルがない(まだ作られていない・もう消された)ときは、何も返さない。
function Read-ReportLines([string]$path) {
    # 「あるか確かめてから開く」と、その間に書いた側が消したとき、開くのに失敗する(解除では、昇格した側が終わる前に消す)。
    # そのため、確かめずに開き、なかったときの例外だけを、「まだ何もない」として扱う
    try {
        # Delete も許す。解除では、書いた側が、読んでいる間にこのファイルを消すことがある
        $stream = New-Object IO.FileStream($path, [IO.FileMode]::Open, [IO.FileAccess]::Read, [IO.FileShare]'ReadWrite, Delete')
    } catch [IO.FileNotFoundException], [IO.DirectoryNotFoundException], [UnauthorizedAccessException] {
        # UnauthorizedAccessException は、消す途中(削除の予約中)のファイルを開いたとき
        return
    } catch {
        # New-Object は、.NET の例外を MethodInvocationException で包むので、中を見る
        $inner = $_.Exception.InnerException
        if ($inner -is [IO.FileNotFoundException] -or $inner -is [IO.DirectoryNotFoundException] -or $inner -is [UnauthorizedAccessException]) { return }
        throw
    }
    try { $text = (New-Object IO.StreamReader($stream)).ReadToEnd() } finally { $stream.Dispose() }
    $end = $text.LastIndexOf("`n")
    if ($end -ge 0) { $text.Substring(0, $end) -split "`r?`n" }
}

# 昇格して、PowerShell を動かす。終了コードを読めるように、プロセスを返す(待たない)。
function Start-Elevated([string[]]$argList, [switch]$Hidden) {
    $style = if ($Hidden) { 'Hidden' } else { 'Normal' }
    $p = Start-Process powershell -Verb RunAs -ArgumentList $argList -WindowStyle $style -PassThru
    $null = $p.Handle
    return $p
}
