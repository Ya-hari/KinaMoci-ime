import { useState } from 'react'
import { ActionButton } from '../components/Button'
import { Footer } from '../components/Footer'
import { Header } from '../components/Header'
import { sentIds, withdraw } from '../typing/send'
import styles from './Withdraw.module.css'

/** 送った記録の取り消し。送ったブラウザに残した番号を使う */
export function Withdraw() {
  const [count] = useState(() => sentIds().length)
  const [state, setState] = useState<'ready' | 'working' | 'done' | 'failed'>('ready')

  const submit = async () => {
    setState('working')
    await withdraw().then(
      () => setState('done'),
      () => setState('failed'),
    )
  }

  return (
    <>
      <Header current="typing" />
      <main className={styles.main}>
        <h1>送った記録の取り消し</h1>
        {count === 0 ? (
          <p>このブラウザから送った記録はありません。</p>
        ) : state === 'done' ? (
          <p role="status">取り消しました。受け取った記録を消しました。</p>
        ) : (
          <>
            <p>このブラウザから送った記録が {count} 回分あります。取り消すと、全部消えて、元に戻せません。</p>
            {state === 'failed' && <p role="alert">取り消せませんでした。もう一度押してください。</p>}
            <ActionButton look="primary" disabled={state === 'working'} onClick={() => void submit()}>
              取り消す
            </ActionButton>
          </>
        )}
        <a href="/typing">急ぎ打ちへ</a>
      </main>
      <Footer />
    </>
  )
}
