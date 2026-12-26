import { motion } from 'motion/react'
import { REPOSITORY_URL, type SiteData } from '../../shared/releases'
import { LinkButton } from '../components/Button'
import { Footer } from '../components/Footer'
import { Header } from '../components/Header'
import { Notice } from '../components/Notice'
import { ReleaseCard } from '../components/ReleaseCard'
import { Reveal } from '../components/Reveal'
import { TypingDemo } from '../components/TypingDemo'
import { usePress } from '../components/usePress'
import styles from './Top.module.css'

/** 最新の setup.exe と Linux 版。worker/index.ts が GitHub のファイルへ飛ばす */
const DOWNLOAD_URL = '/download/windows'
const LINUX_DOWNLOAD_URL = '/download/linux'

/** worker/index.ts が HTML に入れた、リリースの情報。まだないとき(公開してすぐなど)は null */
const data: SiteData | null = JSON.parse(document.getElementById('site-data')?.textContent || 'null')
const latestVersion = data?.releases[0]?.version

export function Top() {
  return (
    <>
      <Header top />
      <main>
        <Notice wrapper={styles.notice} />
        <Hero />
        <Features />
        <Privacy />
        <Install />
        <CodeSigning />
        <News />
        <Questions />
      </main>
      <Footer />
    </>
  )
}

function Hero() {
  return (
    <section id="top" className={styles.hero}>
      <Reveal>
        <h1 className={styles.catch}>
          <span>急いで打っても、</span>
          <span>ちゃんとした文になる。</span>
        </h1>
      </Reveal>
      <Reveal order={1}>
        <p className={styles.lead}>打ち間違いを吸収し、日本語と英語を自動で見分ける日本語入力です。Windows と Linux(fcitx5・実験的)で使えます。</p>
      </Reveal>
      <Reveal order={2} className={styles.actions}>
        <LinkButton look="primary" href={DOWNLOAD_URL} className={styles.download}>
          <span>ダウンロード</span>
          <span className={styles.downloadNote}>Windows 10・11 / 無料</span>
        </LinkButton>
        <LinkButton look="plain" href={REPOSITORY_URL} className={styles.source}>
          ソースを見る
        </LinkButton>
      </Reveal>
      <Reveal order={3}>
        <p className={styles.facts}>
          {data && latestVersion && (
            <>
              最新の版 {latestVersion} ・ 累計 <strong>{data.downloads.toLocaleString('ja-JP')}</strong> ダウンロード ・{' '}
            </>
          )}
          オープンソース ・ 打った文字は送りません
        </p>
      </Reveal>
      <Reveal order={4} className={styles.demo}>
        <TypingDemo />
      </Reveal>
    </section>
  )
}

function Features() {
  return (
    <section id="features" className={styles.features}>
      <div className={styles.featuresInner}>
        <Reveal>
          <h2 className={styles.featuresTitle}>できること</h2>
        </Reveal>

        <div className={styles.feature}>
          <Reveal className={styles.featureText}>
            <h3>
              打ち間違えても、
              <br />
              そのまま変換。
            </h3>
            <p>押し間違いや抜けを、前後の言葉から直します。違ったら Esc で、打ったとおりに戻せます。</p>
          </Reveal>
          <Reveal order={1} className={styles.example}>
            <span className={styles.keys}>
              kyouha <span className={styles.typo}>amgea</span> furusou
            </span>
            <span className={styles.converted}>今日は雨が降りそう</span>
          </Reveal>
        </div>

        <div className={`${styles.feature} ${styles.featureReversed}`}>
          <Reveal order={1} className={styles.example}>
            <span className={styles.keys}>kinou pushshita commit</span>
            <span className={styles.converted}>昨日pushしたcommit</span>
          </Reveal>
          <Reveal className={styles.featureText}>
            <h3>
              英単語は、
              <br />
              英字のまま。
            </h3>
            <p>英単語は英字のまま。切り替えのキーを押さずに、そのまま続けて打てます。</p>
          </Reveal>
        </div>

        <div className={styles.feature}>
          <Reveal className={styles.featureText}>
            <h3>
              選ぶたびに、
              <br />
              覚えていく。
            </h3>
            <p>選んだ言葉を覚えます。Ctrl+F7 で、名前や専門の言葉も登録できます。</p>
          </Reveal>
          <Reveal order={1} className={`${styles.example} ${styles.dictionary}`}>
            <div className={styles.word}>
              <span>きなもち</span>
              <strong>KinaMoci</strong>
            </div>
            <div className={styles.word}>
              <span>やーはり</span>
              <strong>やーはり</strong>
            </div>
            <span className={styles.caption}>ユーザー辞書(Ctrl+F7)</span>
          </Reveal>
        </div>

        <Reveal>
          <p className={styles.more}>ほかにも、ライブ変換や予測変換。どれも設定でオフにできます。</p>
        </Reveal>
      </div>
    </section>
  )
}

const PROMISES = [
  { title: '変換は手元だけで', text: '変換はネットにつながりません。学習と辞書も、手元にだけ残ります。' },
  {
    title: '記録は、最初はオフ',
    text: '打ち間違いの記録は、オンにしても手元だけ。パスワードの欄では記録しません。',
  },
  {
    title: '中身はすべて公開',
    text: 'ソースは GitHub で誰でも読めます。配るファイルには、作られた場所の証明も付けています。',
  },
]

function Privacy() {
  return (
    <section id="privacy" className={styles.privacy}>
      <div className={styles.privacyInner}>
        <Reveal>
          <h2>打った文字は、外に出ない。</h2>
        </Reveal>
        <div className={styles.promises}>
          {PROMISES.map(({ title, text }, i) => (
            <Reveal key={title} order={i} className={styles.promise}>
              <h3>{title}</h3>
              <p>{text}</p>
            </Reveal>
          ))}
        </div>
      </div>
    </section>
  )
}

const STEPS = [
  { title: 'setup.exe を開く', text: '管理者の確認で「はい」。' },
  { title: 'Win+Space で選ぶ', text: '「日本語 - KinaMoci」を選ぶだけ。サインアウトは不要です。' },
  { title: 'いつもどおり打つ', text: '合わない機能は、設定画面でオフにできます。' },
]

function Install() {
  return (
    <section id="install" className={styles.install}>
      <div className={styles.steps}>
        <Reveal>
          <h2 className={styles.title}>入れ方</h2>
        </Reveal>
        <ol>
          {STEPS.map(({ title, text }, i) => (
            <li key={title}>
              <Reveal order={i} className={styles.step}>
                <span className={styles.stepNumber}>{i + 1}</span>
                <div className={styles.stepText}>
                  <span className={styles.stepTitle}>{title}</span>
                  <span className={styles.stepNote}>{text}</span>
                </div>
              </Reveal>
            </li>
          ))}
        </ol>
        <Reveal className={styles.linux}>
          <h3>Linux(fcitx5・実験的)</h3>
          <p>
            配布物(.tar.zst)を展開して、<code>./install.sh</code> を動かします。Debian 13・Ubuntu 24.04・Fedora・Arch
            などで使えます。くわしくは、<a href="/guide#linux">使い方の「Linux 版」</a>を見てください。
          </p>
          <a href={LINUX_DOWNLOAD_URL}>Linux 版をダウンロード</a>
        </Reveal>
      </div>
      <Reveal order={1} className={styles.latestColumn}>
        <motion.div className={styles.latest} {...usePress('card')}>
          {latestVersion && (
            <>
              <span className={styles.latestLabel}>最新の版</span>
              <span className={styles.latestVersion}>{latestVersion}</span>
            </>
          )}
          <span className={styles.latestNote}>Windows 10・11(64 ビット)</span>
          {data && (
            <span className={styles.downloads}>
              累計ダウンロード <strong>{data.downloads.toLocaleString('ja-JP')}</strong> 回
            </span>
          )}
          <LinkButton look="flat" href={DOWNLOAD_URL}>
            setup.exe をダウンロード
          </LinkButton>
          <p className={styles.caution}>
            まだ署名がなく(申請の準備中)、Windows が警告を出すことがあります。打てなくなったら、スタートメニューの「KinaMoci
            の復旧」から戻せます。
          </p>
        </motion.div>
      </Reveal>
    </section>
  )
}

const OWNER_URL = 'https://github.com/Ya-hari'

/** SignPath Foundation の条件で、ダウンロードの近くに置く。中身は README.md の「コード署名の方針」と同じにする */
function CodeSigning() {
  return (
    <section id="code-signing" className={styles.signing}>
      <div className={styles.signingInner}>
        <h2 className={styles.signingTitle}>
          コード署名の方針 <span lang="en">(Code signing policy)</span>
        </h2>
        <p>
          <strong>今の状態: 申請の準備をしています。</strong>
          <a href="https://signpath.org">SignPath Foundation</a>
          に、オープンソース向けの無償のコード署名を申請する準備をしています。今、配っているファイルには、まだ署名がありません。承認されたら、次の方針で署名します。
        </p>
        <p lang="en" className={styles.signingCredit}>
          Free code signing provided by <a href="https://about.signpath.io">SignPath.io</a>, certificate by{' '}
          <a href="https://signpath.org">SignPath Foundation</a>
        </p>
        <ul className={styles.signingList}>
          <li>署名するもの: Windows 版のインストーラー(setup.exe)と、KinaMoci の実行ファイル・DLL</li>
          <li>
            署名するのは、このリポジトリのソースから、GitHub Actions
            でビルドしたものだけです。手元でビルドしたものや、ほかの人が作ったものには署名しません
          </li>
          <li>ほかのプロジェクトが作ったファイル(同梱するライブラリの DLL など)には、KinaMoci の署名を付けません</li>
          <li>
            秘密鍵: 署名に使う証明書は SignPath Foundation のもので、秘密鍵は SignPath が
            HSM(鍵を外に取り出せないようにする専用の装置)で保管します。KinaMoci のプロジェクトは、秘密鍵を持ちません
          </li>
          <li>署名の前に、毎回、承認する人が確かめます</li>
          <li>
            書く人とレビューする人(Committers and reviewers): <a href={OWNER_URL}>Ya-hari</a>
          </li>
          <li>
            署名を承認する人(Approvers): <a href={OWNER_URL}>Ya-hari</a>
          </li>
          <li>ほかの人からの変更(Pull Request)は、レビューしてから入れます</li>
          <li>メンバーは全員、GitHub と SignPath で二段階認証を使います</li>
          <li>
            プライバシー: <a href="/privacy">プライバシーポリシー</a>
            。変換は PC の中だけで動き、入力した内容も利用状況も送りません。0.6.0 からは、新しい版を確かめるために
            GitHub のリリース一覧を読みます(インストールのときと設定画面で止められます)
          </li>
        </ul>
        <p lang="en" className={styles.signingEnglish}>
          We are preparing to apply to SignPath Foundation for free code signing, and the files are not signed yet. Once accepted,
          only installers (setup.exe), executables and DLLs built by GitHub Actions from the source in{' '}
          <a href={REPOSITORY_URL}>this repository</a> will be signed, and every signing request is approved manually.
          Binaries from other projects are not signed with this certificate. The certificate is issued to SignPath
          Foundation, and its private key is kept on SignPath&apos;s hardware security module (HSM); this project never
          holds the key. All team members use multi-factor authentication for GitHub and SignPath. Committers, reviewers
          and approvers: <a href={OWNER_URL}>Ya-hari</a>; pull requests from others are reviewed before merging. Privacy
          policy: <a href="/privacy">/privacy</a>. KinaMoci never sends what you type or how you use it; starting with
          0.6.0, the settings app reads the GitHub release list to check for updates, which can be turned off in the
          installer and in the settings app.
        </p>
      </div>
    </section>
  )
}

function News() {
  return (
    <section id="news" className={styles.news}>
      <div className={styles.newsInner}>
        <Reveal>
          <h2 className={styles.title}>更新情報</h2>
        </Reveal>
        {data?.releases.map((release, i) => (
          <Reveal key={release.version}>
            <ReleaseCard release={release} latest={i === 0} />
          </Reveal>
        ))}
        <a href={`${REPOSITORY_URL}/releases`} className={styles.allNews}>
          すべての更新を見る
        </a>
      </div>
    </section>
  )
}

const QUESTIONS = [
  { question: 'お金はかかりますか?', answer: 'かかりません。無料で、ソースも公開しています。' },
  {
    question: '日本語が打てなくなったら?',
    answer: 'Windows では、Win+Space で Microsoft IME に戻すか、スタートメニューの「KinaMoci の復旧」を使ってください。',
  },
  {
    question: 'Linux でも使えますか?',
    answer: (
      <>
        fcitx5 で、実験的に使えます。入れ方は<a href="/guide#linux">使い方</a>にあります。
      </>
    ),
  },
  {
    question: '不具合はどこに伝えればいい?',
    answer: (
      <>
        <a href={`${REPOSITORY_URL}/issues`}>GitHub の Issue</a> にお願いします。
      </>
    ),
  },
]

function Questions() {
  return (
    <section id="faq" className={styles.questions}>
      <Reveal>
        <h2 className={styles.title}>よくある質問</h2>
      </Reveal>
      <div className={styles.questionGrid}>
        {QUESTIONS.map(({ question, answer }, i) => (
          <Reveal key={question} order={i} className={styles.question}>
            <h3>{question}</h3>
            <p>{answer}</p>
          </Reveal>
        ))}
      </div>
    </section>
  )
}
