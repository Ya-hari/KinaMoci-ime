import { CONSENT_VERSION, osName, sendable, type SentenceRecord, type Submission } from './record'

/** 送った記録の番号。取り消すときに使う。参加ごとに新しく作る */
const SENT_KEY = 'kinamoci-typing-sent'

export function sentIds(): string[] {
  return JSON.parse(localStorage.getItem(SENT_KEY) ?? '[]') as string[]
}

function keepIds(ids: readonly string[]): void {
  if (ids.length > 0) localStorage.setItem(SENT_KEY, JSON.stringify(ids))
  else localStorage.removeItem(SENT_KEY)
}

/** 断られた理由。画面に出す文は MESSAGES */
export type Failure = 'robot' | 'too-many' | 'nothing' | 'failed'

export class SendError extends Error {
  readonly reason: Failure
  constructor(reason: Failure) {
    super(reason)
    this.reason = reason
  }
}

async function post(path: string, body: unknown): Promise<Response> {
  return fetch(path, {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify(body),
  }).catch(() => {
    throw new SendError('failed')
  })
}

export async function send(records: readonly SentenceRecord[], robotToken: string): Promise<void> {
  const sentences = sendable(records)
  if (sentences.length === 0) throw new SendError('nothing')
  const id = crypto.randomUUID()
  const body: Submission = { id, consentVersion: CONSENT_VERSION, os: osName(navigator.userAgent), sentences, robotToken }
  // 届いたのに返事だけ届かないことがあるので、取り消せるように、番号は送る前に残す
  keepIds([...sentIds(), id])
  const response = await post('/api/typing/send', body)
  if (response.ok) return
  // 5xx は、保存したあとで失敗したかもしれないので、番号を残す
  if (response.status < 500) keepIds(sentIds().filter((sent) => sent !== id))
  throw new SendError(response.status === 403 ? 'robot' : response.status === 429 ? 'too-many' : 'failed')
}

/** このブラウザから送った記録を、全部取り消す */
export async function withdraw(): Promise<void> {
  const response = await post('/api/typing/withdraw', { ids: sentIds() })
  if (!response.ok) throw new SendError('failed')
  keepIds([])
}
