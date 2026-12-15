# セキュリティの方針 / Security Policy

KinaMoci は、打った文字をすべて扱う入力メソッド(IME)です。セキュリティの問題は、特に重く受け止めます。

## 対象の版

修正を出すのは、最新のリリースだけです。古い版は、最新の版に上げてください。

| 版 | 修正の対象 |
| --- | --- |
| 最新のリリース(0.x の最新) | ✅ |
| それより前 | ❌ |

## 報告のしかた

**脆弱性は、公開の Issue に書かないでください。**

GitHub の非公開の報告を使ってください。

1. [この画面(Report a vulnerability)](https://github.com/Ya-hari/KinaMoci-ime/security/advisories/new)を開く(リポジトリの「Security」タブ →「Report a vulnerability」でも同じです)
2. 起きること、再現の手順、影響を書く

報告に、パスワードや個人的な文など、他人に見せたくない入力を含めないでください。

## 報告のあと

- 受け取りの返事は、1 週間以内を目指します(個人の開発なので、遅れることがあります)
- 問題と認めたときは、直し方と公開の時期を、報告してくれた人と相談します。直した版を出したあとに、内容を公開します
- 問題ではないと判断したときも、理由を返します
- 報告してくれた人の名前は、希望があればリリースの説明文などに載せます

## 特に知らせてほしいこと

- 打った内容が、外に送られる・ほかのアプリから読める・ログに残る
- パスワード欄で、入力が学習や記録に残る
- 管理者の権限で動く部分(インストール・解除)の問題
- 悪意のある辞書や設定のファイルで、KinaMoci が乗っ取られる

## English

Please do not open public issues for security problems. Use GitHub's private vulnerability reporting (Security tab → "Report a vulnerability"). Only the latest release receives fixes. We aim to acknowledge reports within a week.
