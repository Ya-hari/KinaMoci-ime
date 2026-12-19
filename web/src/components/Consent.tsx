import { useRef, useState } from 'react'
import { flushSync } from 'react-dom'
import { CONSENT_VERSION } from '../typing/record'
import { saveResult, type TypingResult } from '../typing/result'
import { send, SendError, type Failure } from '../typing/send'
import { confirmHuman } from '../typing/turnstile'
import styles from './Consent.module.css'

const MESSAGES: Record<Failure, string> = {
  robot: 'ロボットでないことを確かめられませんでした。もう一度「送る」を押してください。',
  'too-many': '短い間に何度も送られています。しばらくしてから、もう一度送ってください。',
  nothing: 'お手本と大きく違うので、送れる記録がありません。',
  failed: '送れませんでした。もう一度「送る」を押してください。',
}

/** 送る前の確認。2 つのチェックが入り、「送る」を押して、Turnstile を通ったときにだけ送る */
export function Consent({ result }: { result: TypingResult }) {
  const [agreed, setAgreed] = useState(false)
  const [allowed, setAllowed] = useState(false)
  const [state, setState] = useState<'ready' | 'sending' | 'sent' | Failure>(result.sent ? 'sent' : 'ready')
  const robot = useRef<HTMLDivElement>(null)
  const ready = agreed && allowed && state !== 'sending'

  const submit = async () => {
    flushSync(() => setState('sending'))
    try {
      const token = await confirmHuman(robot.current!).catch(() => {
        throw new SendError('robot')
      })
      await send(result.sentences, token)
      // 読み込み直しても、同じ記録を 2 回送らないように
      saveResult({ ...result, sent: true })
      setState('sent')
    } catch (error) {
      setState(error instanceof SendError ? error.reason : 'failed')
    }
  }

  return (
    <section aria-labelledby="give" className={styles.consent}>
      <div className={styles.consentHeading}>
        <h2 id="give">送る前の確認</h2>
        <span>同意の文 版 {CONSENT_VERSION}</span>
      </div>
      <p>
        結果を送ると、KinaMoci の打ち間違いの直し方を良くするために使います。送るかどうかは、あなたが決めてください。送らなくても、結果はこのまま見られます。
      </p>
      <p className={styles.warning}>研究に使えるように、公開することがあります。公開したあとは、取り消せません。</p>
      <details className={styles.details}>
        <summary>送るものと、知っておいてほしいこと</summary>
        <div className={styles.detailsBody}>
          <div>
            <h3>送るもの</h3>
            <ul>
              <li>文ごとのキーの記録(どのキーを、いつ押して、いつ離したか)</li>
              <li>OS の種類</li>
              <li>参加ごとのランダムな番号</li>
            </ul>
            <p>
              キーの記録から、打った文字はわかります。打つのは、お手本の文だけです。名前、メールアドレス、アカウントは、受け取りません。
            </p>
          </div>
          <div>
            <h3>知っておいてほしいこと</h3>
            <ul>
              <li>研究に使えるように、公開することがあります。公開したあとは、取り消せません。</li>
              <li>公開するときのライセンスは、CC BY 4.0 です。</li>
              <li>公開する前なら、送ったときと同じブラウザからだけ、取り消せます。</li>
              <li>受け取ってから、最長 3 年で消します(公開した分は残ります)。</li>
              <li>送るときの IP アドレスは、送りすぎを防ぐためだけに使い、1 日で消します。</li>
            </ul>
          </div>
        </div>
      </details>
      <div className={styles.checks}>
        <label>
          <input type="checkbox" checked={agreed} onChange={(event) => setAgreed(event.target.checked)} />
          内容を読んで、送ることにした
        </label>
        <label>
          <input type="checkbox" checked={allowed} onChange={(event) => setAllowed(event.target.checked)} />
          18 歳以上です。または、保護者の了解をもらっています
        </label>
      </div>
      {state === 'sent' ? (
        <p role="status" className={styles.message}>
          送りました。ありがとうございます。
        </p>
      ) : (
        <>
          <div className={styles.send}>
            <div className={styles.robot}>
              {state === 'sending' ? <div ref={robot} /> : 'ロボットでないかの確認'}
            </div>
            <button type="button" disabled={!ready} onClick={() => void submit()}>
              送る
            </button>
          </div>
          {state !== 'sending' && state !== 'ready' && (
            <p role="alert" className={styles.message}>
              {MESSAGES[state]}
            </p>
          )}
        </>
      )}
      <p className={styles.small}>
        詳しくは、<a href="/privacy">プライバシーポリシー</a>を見てください。
      </p>
    </section>
  )
}
