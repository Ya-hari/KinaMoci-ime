# IME 用パイプ(DLL ↔ サーバー)と、Session

**状態: 決定(PR 3 で実装する)。** アプリの中の DLL(`kinamoci_tsf.dll`)と、サーバー(`kinamoci-server`)の間の約束です。
管理用パイプ([ipc.md](ipc.md))と、同じ作り(長さつき JSON、`Hello`、`id`)にしてあります。

## 方針

- **入力中の状態(Session)は、サーバーが持つ。** DLL は、キーを送って、返ってきた結果を、アプリの画面に反映するだけ。変換のきまりを直しても、サーバーを再起動するだけで済み、アプリを開き直さなくてよい(DLL は、アプリに読み込まれたままになるため)
- **サーバーが落ちても、アプリを巻き込まない。** DLL は、入力中の文字を写しで持っておき、サーバーが答えない・落ちたときは、ひらがなで確定して、ローカルの動き(PR 1 の殻)に切り替える
- **DLL は薄いまま。** 辞書・変換・候補の選択は、サーバー。DLL に残るのは、Windows のキー → [`Key`](#キーの形) の変換、画面への反映、サーバーとの通信、逃げ道だけ

## PR の分け方

| PR | 中身 | 確かめ方 |
|---|---|---|
| **3a** | `kinamoci-core::session`(Session の動き)、`kinamoci-ipc::ime`(この文書の型)、サーバーへのエンジンの組み込み(辞書の読み込み・`engine` が `loading` → `running`)と、IME 用パイプ | Windows なしで、単体テスト。`ctl` に似た小さなクライアントで、キーを送って、結果を見る |
| **3b** | DLL からサーバーへつなぐ。サーバーの自動起動。`install.ps1` が、サーバーと辞書をコピーする | メモ帳で、Space で変換できる |

候補ウィンドウは PR 4(**DLL が、アプリのプロセスの中で描く**)、文節変換は PR 5、学習は PR 6。

## パイプ

- 名前: `\\.\pipe\kinamoci-<ユーザーの SID>-ime`(`kinamoci-ipc::pipe::ime_pipe_path_for`)
- 通信の形・上限・エラーは、管理用パイプと同じ(4 バイトの長さ + UTF-8 の JSON、上限 1 MiB、`{ "id", "method", "params" }` と `{ "id", "result" }` / `{ "id", "error" }`)
- **アクセス権:** そのユーザーと、**ストアアプリ(AppContainer)**だけがつなげる。リモートからは、つなげない。SDDL は次のとおり。
  ```text
  D:P(A;;GA;;;<ユーザーの SID>)(A;;GRGW;;;S-1-15-2-1)(A;;GRGW;;;S-1-15-2-2)S:(ML;;NW;;;LW)
  ```
  - `S-1-15-2-1` は ALL APPLICATION PACKAGES、`S-1-15-2-2` は ALL RESTRICTED APPLICATION PACKAGES。**AppContainer のプロセスは、ユーザーの SID への許可だけでは、アクセスを通してもらえない**(この 2 つへの許可が要る)
  - `S:(ML;;NW;;;LW)` は、整合性レベルを Low にする。管理者権限(昇格)で動くアプリから、サーバーが起動されても、ふつうのアプリや AppContainer(Low)が、つなげなくならないため
  - この PC で調べた結果: **メモ帳は、ストア版でも AppContainer ではない**(マニフェストが `runFullTrust`、トークンも通常)。AppContainer で動いているのは、`SearchHost`(スタートメニューの検索窓)・`copilotapp` など。つながるかの確認は、3b で、検索窓で打って行う
- 接続は、DLL の 1 回の起動(`Activate`、アプリのスレッドごと)につき 1 本。切れたら、Session も消える

## 要求の一覧(protocol 1)

### `Hello`

```text
params: { "protocol": 1, "client": "kinamoci-tsf", "client_version": "0.1.0", "app": "exe:notepad" }   // app は、アプリごとの最初の入力モードと、ログに使う。省略できる
result: { "protocol": 1, "server_version": "0.1.0", "engine": "running" }
```

`engine` は、`"loading"`(辞書を読み込み中)・`"running"`・`"error"`(辞書を読めなかった)。
`Hello` の前に、ほかの要求が来たら `hello_required`。対応していない `protocol` は `unsupported_protocol`([ipc.md](ipc.md) と同じ)。

### `CreateSession` / `DeleteSession`

```text
CreateSession   params: {}                  result: { "session": 1, "mode": "hiragana" }
DeleteSession   params: { "session": 1 }    result: {}
```

- Session は、1 つの接続の中で、いくつでも作れる(上限 16)。DLL は、アプリのスレッドごとに 1 つ作り、文書(TSF のコンテキスト)が変わるときは、`Reset` する
- 知らない `session` は `unknown_session`
- `mode` は、その Session の最初の入力モード(`"hiragana"` か `"direct"`。「入力モード」を参照)。サーバーが、`Hello` の `app` から決める。省略されたら(古いサーバー)、DLL は、組み込みの一覧のモードのままにする

### `TestKey`

このキーを、IME が受け取るか(アプリに渡さないか)を答える。**状態は変えない。** DLL の `OnTestKeyDown` が使う。

```text
params: { "session": 1, "key": { "kind": "char", "char": "k" }, "modifiers": { "ctrl": false, "alt": false, "shift": false } }
result: { "eaten": true }
```

### `SendKey`

キーを処理して、画面に反映する内容を返す。DLL の `OnKeyDown` が使う。`params` は `TestKey` と同じ。

```text
result: {
  "consumed": true,                 // false なら、アプリに渡す(DLL は、何もしない)
  "committed": "きょうは",          // 確定した文字列。なければ null
  "preedit": {                      // 入力中(下線つき)の文字列。入力中でなければ null
    "text": "きょうは",
    "cursor": 4,                    // text の中のカーソルの位置(文字の数。Unicode のコードポイント単位)。DLL は、画面のカーソルを、ここに置く
    "state": "input"                // "input"(読みの入力中。点線)| "converting"(変換後を選んでいる。実線)
  },
  "notice": null,                   // "engine_not_ready" など、知らせたいこと。なければ null
  "mode": "hiragana",               // キーを処理したあとの入力モード。省略されたら(古いサーバー)、分からない
  "candidates": null                // 変換中だけ、下の形。null なら、DLL は候補ウィンドウを閉じる
}
```

- DLL は、`committed` があれば、先にアプリに挿入して、そのあと `preedit` を、入力中の文字として出す(確定したあとに、新しい入力が始まることがある)
- **`preedit` が `null` で、`committed` もないとき**は、入力中の文字を消す(取り消し)
- `cursor` は、読みの入力中は、← →・Home・End で動く。変換中は、選んでいる文節の終わり
- 変換中は、`candidates` に、**選んでいる文節**の候補と、その文節の場所が入る(足しただけなので、protocol は上げない。古いサーバーなら、候補ウィンドウと文節の下線は出ない)
  ```text
  "candidates": {
    "items": ["今日は", "きょうは", "キョウハ"],
    "selected": 0,                  // いま選んでいる番号(0 から)
    "clause_start": 0,              // 選んでいる文節の、preedit.text の中の始まりと長さ(文字の数)
    "clause_len": 3
  }
  ```
- DLL は、選んでいる文節に太い下線、ほかの文節に細い下線を付け、候補ウィンドウを、その文節のそばに出す(「候補ウィンドウ」を参照)

### `Reset`

Session の状態を、**確定せずに**捨てる(アプリの側が、入力中の文字列を終わらせたとき。クリックで別の場所に移ったときなど。文字は、すでにアプリに残っている)。

```text
params: { "session": 1 }    result: {}
```

### `Commit`

いま画面に出ている内容(入力中なら読み、変換中なら選んでいる候補)で、確定させる。DLL が、フォーカスの移動などで、入力中の文字を確定させたいとき。

```text
params: { "session": 1 }    result: <SendKey と同じ形>
```

### これから足すもの(予約。protocol は上げない)

- 入力モードの種類を増やすこと(全角英数・カタカナなど)

## 候補ウィンドウ

**DLL が、アプリのプロセスの中で、GDI で描く。** 文字の画面上の位置(`ITfContextView::GetTextExt`)は DLL だけが分かり、窓の持ち主をアプリの窓にできるため。サーバーは、候補の文字列を渡すだけ。

- 変換中は、いつも出す。1 ページ 9 件。10 件以上のときは、右下に「候補 いまの番号/全部の数」(例: 候補 3/11)も出す。各候補の前の番号(1〜9)の数字キーで、その候補を選べる
- アプリが、文字の画面上の位置を教えないときは、窓を出さない
- フォーカスを奪わない窓。フォーカスが外れた・変換が終わった・`Reset` のときに閉じる
- **窓を作る・描くのに失敗しても(パニックも)、アプリを落とさず、窓を出さないで、入力は続ける。** 失敗は `tsf.log` に書く
- 0.1.0 は、素朴な見た目。全画面のアプリなどでは出ないことがある(`ITfUIElementMgr` は使っていない)

## 入力モード

`Session` は、入力モードを持つ。

| モード | 動き |
|---|---|
| `hiragana`(既定) | ローマ字をひらがなにして、Space で変換する(いままでの動き) |
| `direct` | IME は何もしない。すべてのキーを、アプリに渡す(`consumed: false`、`TestKey` は `eaten: false`)。切り替えのキーだけ、受け取る |

- 切り替えは、`toggle_mode`(半角/全角キー)。**入力中に押したら、画面に出ているとおりに確定して(変換中なら、選んでいる候補)、そのあと切り替える。**
- どの `SendKey`・`Commit` の結果にも、処理したあとの `mode` が入る。DLL は、これを写して持ち、**直接入力のときは、サーバーに聞かずに「受け取らない」と答える**(打鍵ごとの通信がない)
- サーバーが落ちて、つなぎ直すとき、利用者が切り替えていれば、DLL は、新しい Session に `toggle_mode` を送って、**利用者のモードに合わせさせる**(ターミナルで直接入力にしていて、サーバーの再起動のあとに、ひらがなに戻らないように)。利用者が切り替えていなければ、サーバーの最初のモードに従う
- DLL だけで動く逃げ道(サーバーなし)でも、同じ切り替えができる

### アプリごとの最初のモード

- アプリは、**「種類:値」の文字列**で指す。Windows の DLL は、`exe:<実行ファイル名を小文字にして、.exe を外したもの>` を送る(`exe:code`)。知らない形は、どの一覧にも合わないものとして扱う(protocol は上げない)
- 見る順: **利用者の一覧**(`settings.json` の `app_modes`。[settings.md](settings.md))→ **組み込みの一覧** → 設定の `default_initial_mode`(既定は `hiragana`)。判定は `kinamoci-core` の `app_modes`(OS に依存しない)
- 組み込みの一覧は、`direct`: `windowsterminal`・`cmd`・`powershell`・`pwsh`・`conhost`・`code`・`cursor`
- DLL は、サーバーに聞くまで(と、サーバーがないとき)、組み込みの一覧を使う。`Activate` は**待たない**。別のスレッドでサーバーに聞き、答えが届いたら、モードとタスクバーの表示を直す(`mode_query.rs`)。そのあいだに利用者が切り替えた・打ち始めたときは、答えを使わない。聞けなければ、失敗に数えず、サーバーも起動せず、最初の打鍵でつなぐ。直接入力で始まるアプリでは、そのときに聞けていなければ、**最初の打鍵で 1 回だけ聞く**
- 決めるのは、`Activate` ごと。入力欄が変わっても、決め直さない

### タスクバーの表示

言語バーの項目(`GUID_LBI_INPUTMODE`)を、DLL が足す(`lang_bar.rs`)。サーバーとの約束は、変わらない。

- 「あ」(ひらがな)と「A」(英数)を出す。アイコンは、そのつど GDI で描く。色は、Windows がタスクバーの明暗に合わせる
- 文字は、タスクバーの文字(時計など)になじむように、標準の太さにする(「A」は Segoe UI、「あ」は Yu Gothic UI)。大きさは、タスクバーの拡大率に合わせる(100% で 16 画素、200% で 32 画素)
- **左クリック**: 半角/全角キーと同じ(`toggle_mode`。入力中なら、先に確定する)。**切り替わるのは、いま打っているアプリだけ**
- **右クリック**: 「ひらがな」「英数」「使い方」「設定を開く」「KinaMoci の復旧」「KinaMoci について」。AppContainer のアプリと昇格したアプリでは、ほかのプログラムを開く項目を、選べない
- 出せなくても、入力は続ける(`tsf.log` に書く)。緊急停止のときは、出さない
- 表示には、TSF のカテゴリ `GUID_TFCAT_TIPCAP_SYSTRAYSUPPORT` の登録が要る(更新のあと、登録し直される)
- 入力モードは、Windows にも伝える(`input_mode.rs`。コンパートメントの「オン・オフ」と「変換モード」)。カテゴリ `GUID_TFCAT_TIPCAP_INPUTMODECOMPARTMENT` を登録する。伝えるだけで、アプリなどが書き換えても、KinaMoci のモードは変えない

## キーの形

Windows の仮想キーコードには、依存しない形で送る(DLL が、`keys.rs` で変換する)。

```text
{ "kind": "char", "char": "k" }       // 文字が出るキー。キーボード配列と、Shift・CapsLock が反映された結果の 1 文字
{ "kind": "space" }  { "kind": "enter" }  { "kind": "backspace" }  { "kind": "delete" }  { "kind": "escape" }  { "kind": "tab" }
{ "kind": "left" }  { "kind": "right" }  { "kind": "up" }  { "kind": "down" }
{ "kind": "home" }  { "kind": "end" }  { "kind": "page_up" }  { "kind": "page_down" }
{ "kind": "toggle_mode" }             // 入力モードの切り替え(半角/全角キー)。どのモードでも、どの状態でも、受け取る
{ "kind": "other" }                   // 上のどれでもない、文字の出ないキー(F1 など)。入力中なら、読みのまま確定して、そのキーは捨てる
```

- `modifiers` は、`ctrl`・`alt`・`shift`・`keypad`(テンキーの数字・記号)(どれも、省略すると `false`)。`char` に Shift は反映済みなので、`shift` が意味を持つのは、Shift+Space(前の候補)などだけ
- **送らないキー**: Shift・Ctrl・Alt・CapsLock などの単独のキー(DLL が、そのままアプリに渡す)。半角/全角キーは `toggle_mode`(日本語キーボードの `VK_OEM_AUTO`・`VK_OEM_ENLW` と、Alt+`VK_KANJI` は、TSF の予約キーで受け取る。修飾なしの `VK_KANJI` は、ふつうのキーとして受け取る)。そのほかの IME 用のキー(変換・無変換・かななど)は、まだ送らない(DLL が、何もしない)。サーバーは、知らない `kind` を `other` として扱う(新しい DLL が、古いサーバーにつないでも、エラーにならない)

## Session の動き

状態は 3 つ: **直接**(入力中でない)、**入力**(読みを打っている)、**変換**(候補を選んでいる)。いまの PR 1 の動き(`input.rs`)を、そのまま引き継ぐ。変換の部分が、新しい。

| 状態 | キー | 動き |
|---|---|---|
| 直接 | 英字・数字・記号(テンキーを除く) | 入力を始める(入力へ) |
| 直接 | ほかのすべて(テンキーの数字・記号、Space・Enter など)、Ctrl/Alt つき | 受け取らない(`consumed: false`) |
| 入力 | 文字(テンキーも) | 読みに足す(ローマ字 → ひらがな。下の「英字・数字・記号」) |
| 入力 | Backspace | 見えている最後の 1 文字を消す。かなになった文字は、かな 1 文字(`きょ` → `き`)。まだかなにならないローマ字は、打った 1 文字(`ｋｙ` → `ｋ`)。空になったら、直接へ |
| 入力 | **Space** | **変換**する(変換へ)。エンジンがまだなら、読みのまま確定して、`notice: "engine_not_ready"` |
| 入力 | Enter | 読み(ひらがな)のまま確定(直接へ) |
| 入力 | Esc | 取り消し(直接へ) |
| 入力 | **Delete** | カーソルの右を 1 文字消す(かな 1 文字ずつ。末尾では何もしない。全部消えたら、直接へ) |
| 入力 | **← →・Home・End** | 読みの中で、カーソルを動かす(文字は、カーソルの位置に入り、Backspace はカーソルの左を消す。端では動かない。Space で変換するときは、カーソルの位置にかかわらず、読み全体) |
| 入力 | Shift+← → ↑ ↓・Shift+Home・Shift+End | 何もしない(確定しない。キーは受け取って捨てる。`TestKey` も `eaten: true`) |
| 入力 | ↑↓・Tab・Page Up/Down など、Ctrl/Alt つき | 読みのまま確定して、そのキーは捨てる(アプリの操作に、巻き込まない。PR 1 と同じ) |
| 変換 | **← →** | 前・次の文節へ移る(端では動かない) |
| 変換 | **Home・End** | 最初・最後の文節へ移る(確定しない) |
| 変換 | **Shift+← →** | 選んでいる文節を、1 文字短く・長くする(1 文字より短くしない。読みの末尾より先へは伸ばさない)。その文節の候補を選び直し、あとの読みは、文節に分け直す。前の文節は、そのまま |
| 変換 | Space・↓・Tab | 選んでいる文節の、次の候補(最後の次は、最初) |
| 変換 | Shift+Space・↑・Shift+Tab | 選んでいる文節の、前の候補(最初の前は、最後) |
| 変換 | **1〜9** | 選んでいる文節の、いまのページのその番号の候補を選ぶ(確定はしない)。その番号の候補がなければ、何もしない |
| 変換 | Enter | 全部の文節を、選んでいる候補で確定(直接へ) |
| 変換 | Esc・Backspace | 読みに戻る(入力へ。読みは、そのまま) |
| 変換 | 文字 | 選んでいる候補で確定して、その文字から、新しい入力を始める(`committed` と `preedit` が、両方入る) |
| 変換 | テンキーの数字・記号(上の 1〜9 を除く) | 選んでいる候補と、その文字を確定する(直接へ) |
| 変換 | Delete・Page Up/Down など、Ctrl/Alt つき | 選んでいる候補で確定して、そのキーは捨てる |

**英字・数字・記号**

- 数字と記号は、半角のまま入る。`,` `.` `-` は、いつもは `、` `。` `ー`。数字の間(`3.14`・`1,000`)、英数字の間の `-`(`090-1234`)、矢印(`->`・`<-`)、先頭の負の数(`-5`)では、半角になる(あとの文字を打った時点で変わる)
- かなにならない英字・数字・記号が続く部分は、途中で区切らず、1 語にする(`crates/kinamoci-core/src/alnum.rs`)。数には算用数字の品詞を付けるので、`100円` のように後ろの語とつながる。まとまりの中で始まる・終わる辞書の語は使わない(先頭から後ろへ続く語は使う)
- 候補は、打ったとおりの半角が 1 位。英字は 全角・先頭だけ大文字・全部大文字、数字は 全角・漢数字(`百二十三`・`一二三`)、記号は似た記号(`->` → `→`・`⇒`)と全角。後ろに語が続く文節は、辞書の候補のあとに、まとまりを替えたもの(`１００円`・`百円`)

**変換のしかた**

- 読みは、入力中のひらがな(最後の `n` は「ん」にする)。エンジン(`Converter`)で、読み全体の 1 位の並び方を求めて、文節に分ける
- **言語モデル**(3-gram)があれば、N-best の 50 件を並べ替えて(重み 0.5)、その 1 位を文節に分ける。入力の全体が 1 つの文節なら、候補の一覧も並べ替えた順。文節が 2 つ以上のときの 2 番目以降の候補と、Shift+← → で長さを変えた文節の候補は、辞書の順。長さを変えたあとの区切り直しは、並べ替えた 1 位を使う
- **文節**: Mozc の品詞の名前(連接表)で、自立語に、付属語(助詞・助動詞、接尾、非自立など)をくっつける。接頭詞は次の語に、数は続く数にくっつける。辞書で「形容詞 + 名詞」が 1 語になっているもの(「いい天気」)は、辞書の 2 語に分けてから区切る(分けられないときは、そのまま)。品詞の名前がないときは、語ごと(`crates/kinamoci-core/src/bunsetsu.rs`)
- **候補の並び**(文節ごと): 1 位の並び方の表記 → その文節の読みだけの N-best(10 件。上の、1 つの文節だけのときは並べ替えた 10 件。表記が同じものは、1 つにする)→ 読みのひらがな → カタカナ(まだ入っていないもの)。長さを変えた文節は、1 位の表記を除いた並び
- 変換中の `preedit.text` は、選んでいる候補(実線の下線)

## サーバーが、エンジンを読み込むこと(3a)

- 辞書は、`kinamoci-server.exe` の隣の `..\data\` の `base-mozc.kmdic`・`sudachi.kmdic`・`mozc.kmcon`(`--data-dir` で変えられる)。mmap で開くので、読み込みは速い(辞書だけで、起動 0.06 秒・メモリ 74MB という測定がある)
- 起動したら、別のスレッドで読み込む。読み込み中は `engine: "loading"`、できたら `"running"`、読めなかったら `"error"`(`GetStatus` と IME 用の `Hello` に出る)。読み込み中でも、入力(読みを打つこと)はできる。変換だけが、`engine_not_ready` になる
- 言語モデル(`lm.kmlm`。同じフォルダ。なくてもよい)は、`running` にしたあとで読んで、変換器に付ける(0.6 秒ほど)。付くまでと、ファイルがない・読めないときは、辞書だけで変換する。どちらになったかは、サーバーのログに書く。常駐は、使うほど増えて、言語モデルの分で最大 約 190 MiB
- 管理用の `GetStatus` の `dictionaries` に、読み込んだ辞書(`mozc`・`sudachi`)が入る

## DLL が、サーバーとつなぐこと(3b)

- **時間切れ:** 1 回の要求は、200 ミリ秒で諦める(キーを打つたびに、同期で待つので、短くする)。諦めたら、その接続は使えない
- **逃げ道:** 時間切れ・切断のとき、DLL は、写しの入力中の文字を、ひらがなで確定して、5 秒の間は、ローカルの動き(PR 1 の殻。変換なし)に切り替える。そのあと、つなぎ直しを試す
- **サーバーの自動起動:** パイプが開けないとき、DLL は、自分の隣の `kinamoci-server.exe` を、コンソールの窓なしで起動して(`CreateProcessW`)、最大 1.5 秒、つなぎ直す。サーバーは、ユーザーごとに 1 つだけ。**起動したら、辞書もパイプも触る前に、名前付きミューテックス(`Local\KinaMoci-server-<管理用パイプの名前>`)を取り、取れなければ、何もせずに終了する**(2 つが同時に起動して、管理用と IME 用のパイプを分け合い、両方とも終了することを防ぐ)。パイプの最初のインスタンスが取れなければ終了する、という断りも残してある。すでに動いていれば、起動しない
- **ストアアプリ(AppContainer)で動かすための条件:** 次の 4 つが、すべて要る。
  1. **TSF の登録に、`GUID_TFCAT_TIPCAP_IMMERSIVESUPPORT`(`{13A016DF-560B-46CD-947A-4C3AF1E0E35D}`)を足す(0.1.0 に入れた。実装済み)。** 入っていないと、TSF は、AppContainer のアプリに、DLL を読み込まない(スタートメニューの検索窓で、日本語が入らなかった原因)
  2. パイプに、AppContainer がつなげるアクセス権(上)
  3. DLL とサーバーを置くフォルダを、AppContainer が読めて、実行できるようにする。`%ProgramFiles%` の既定のアクセス権には、`ALL APPLICATION PACKAGES` の読み取りと実行が入っている(この PC で確認済み)ので、`%ProgramFiles%\KinaMoci\` に置けば、追加の設定は要らない
  4. **AppContainer のアプリは、プロセスを起動できない。** DLL が、サーバーを自動起動する方法は、使えない。そこで、**ログオンのときにも、サーバーを起動する**(タスクスケジューラの `\KinaMoci\`。`install.ps1` が登録し、`uninstall.ps1` が消す。登録できなければ `HKCU` の `Run`)。`Run` だけだと、Windows が起動を数分後まで遅らせることがあった(実機で 4 分)。AppContainer のアプリは、そのサーバーに、つなぐだけにする。パイプがない間は、DLL はあきらめず、5 秒・30 秒のあと 60 秒ごとに試す(打鍵のとき)。自動起動の止め方は [recovery.md](recovery.md)
  - AppContainer のアプリでは、DLL が `%LOCALAPPDATA%\KinaMoci\` に書けない(アプリごとの別の場所を指す)。ログは、書けなくても、エラーにしない(いまの作りのまま)
  - **候補ウィンドウが、ストアアプリ(検索窓など)で出るかは、実機で確かめる。** DLL がアプリの中で窓を作る。全画面のアプリでは、アプリ側に描かせる方式(`ITfUIElementMgr`)が要るかもしれない
- **`install.ps1`:** サーバーと辞書もコピーする。置き場所は次のとおり。古いサーバーが動いたままだと、新しい DLL が、古いサーバーとつながるので、登録のときに、管理用パイプの `Shutdown` で止める

```text
%ProgramFiles%\KinaMoci\
  <ハッシュ>\kinamoci_tsf.dll        ← 作り直すたびに、別のフォルダ(PR 1 と同じ)
  <ハッシュ>\kinamoci-server.exe      ← DLL の隣(DLL が、ここから起動する)
  data\base-mozc.kmdic  sudachi.kmdic  mozc.kmcon   ← 辞書は、ハッシュごとに複製しない(約 120MB)
  data\lm.kmlm   ← 言語モデル(約 132 MiB。なくても動く。corpus.md の「配るモデル」)
```

## 版の食い違い

DLL は、アプリに読み込まれたままなので、サーバーより古い(または、新しい)ことがある。

- 要求・応答に、省略できる項目や、新しい `method` を足すだけなら、`protocol` は上げない。**サーバーも DLL も、知らない項目は、無視する**
- 上げるのは、それ以外の変更のとき。`Hello` で食い違いが分かったら、DLL は、ローカルの動きに切り替える(変換はできないが、打てなくはならない)

## 確かめること

- **3a(単体テスト):** Session の動き(上の表の全部の行、`n` の扱い、候補の並び、エンジンなしのとき)、`Hello` の強制・`unknown_session`・上限、メモリの接続での通しの会話、本物のパイプでの通し(ミニ辞書で)
- **3b(手で):** メモ帳で、`kyouha` + Space → 候補、Space で次、Enter で確定、Esc、Backspace。サーバーを止めて(`ctl shutdown`)打つと、ひらがなで確定する(自動起動で、また変換できるようになる)。ほかのアプリでも

## 手で試す(3a。DLL をつなぐ前の確認)

```powershell
cargo run -p kinamoci-server -- --data-dir build                      # サーバー(辞書は、リポジトリの build/)。別のウィンドウで
cargo run -p kinamoci-ipc --example ctl -- status                     # engine が loading → running になる。辞書の一覧が出る
cargo run -p kinamoci-ipc --example ime -- kyouhaiitenkidesune        # 打って、Space で変換する
cargo run -p kinamoci-ipc --example ime -- kyouha --next 2 --commit   # 候補を 2 つ進めて、Enter で確定する
cargo run -p kinamoci-ipc --example ctl -- shutdown                   # 止める(管理用パイプ・IME 用パイプの両方が止まる)
cargo run -p kinamoci-server --bin kinamoci-ctl -- status             # コンソール用の状態の表示(1 行。動いていなければ 3 で終わる)。--json も使える
cargo run -p kinamoci-server --bin kinamoci-ctl -- stop               # 止めて、プロセスが終わるまで待つ(0 = 止まった、1 = 止められなかった)
```

- `ime` の出力は、`SendKey` の結果の JSON そのもの(`committed`・`preedit`・`notice`)
- 辞書(`base-mozc.kmdic`・`sudachi.kmdic`)と連接表(`mozc.kmcon`)は、`--data-dir` で指定する。指定しなければ、実行ファイルの隣の `..\data\`、なければ `data\`(インストールの置き場所。3b)
- サーバーのログ(`%LOCALAPPDATA%\KinaMoci\log\server.log`)には、挨拶・Session の数・エンジンの読み込みの時間だけが書かれる。**打った文字・確定した文字は、書かない**

## 実装

- `crates/kinamoci-core/src/session.rs`: Session(上の表の動き。画面にもパイプにも依存しない)
- `crates/kinamoci-ipc/src/ime.rs`: この文書の型と、`ImeClient`(`Rpc` の上。時間切れ付き)
- `crates/kinamoci-server/src/ime_serve.rs`: 接続の処理(Session の表・上限 16・`unknown_session`)。`engine.rs`: エンジンの読み込み。`pipe.rs`: 2 本のパイプ(IME 用は AppContainer を許し、整合性レベルが Low。実際のアクセス権を、テストで読み返して確かめる)
## 決まったこと

- パイプの整合性レベルは Low にする。あわせて、**ストアアプリ(AppContainer)からもつなげる**ようにする(上の SDDL。3a で実装する)
- 辞書の置き場所は、`%ProgramFiles%\KinaMoci\data\`(DLL のハッシュごとに複製しない)
- 候補の並びは、N-best → ひらがな → カタカナ
- Session はサーバーに置く。PR は 3a と 3b に分ける。IME 用パイプは JSON