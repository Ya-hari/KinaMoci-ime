import { Database } from 'bun:sqlite'
import { afterEach, beforeEach, describe, expect, test } from 'bun:test'
import { readFileSync } from 'node:fs'
import { CONSENT_VERSION, isFarFromModel, osName, type KeyRecord } from '../src/typing/record'
import { buildKeyGraph, remainingKeys } from '../src/typing/romaji'
import { reduceRun, startRun } from '../src/typing/run'
import { SENTENCES } from '../src/typing/sentences'

// Worker の型は DOM の型とぶつかるので、型を読まずに読み込む(worker.test.ts と同じ)
const WORKER: string = '../worker/typing'
const { typingApi, purge, hashIp, networkOf } = (await import(WORKER)) as {
  typingApi(request: Request, env: unknown): Promise<Response>
  purge(db: unknown, now: number): Promise<void>
  hashIp(ip: string, secret: string, now: number): Promise<string>
  networkOf(ip: string): string
}

const keysOf = (reading: string) => {
  const graph = buildKeyGraph(reading)
  return remainingKeys(graph, 0).map((key, i): KeyRecord => [key, i * 50, i * 50 + 30])
}
const model = { reading: SENTENCES[0]!.reading, keys: keysOf(SENTENCES[0]!.reading) }

/** D1 の代わり。SQL は本物の SQLite で動かす */
function fakeD1() {
  const sqlite = new Database(':memory:')
  sqlite.exec(readFileSync(`${import.meta.dir}/../migrations/0001_typing.sql`, 'utf8'))
  const prepare = (sql: string) => ({
    bind: (...values: (string | number)[]) => ({
      run: async () => ({ meta: { changes: sqlite.query(sql).run(...values).changes } }),
    }),
  })
  type Statement = ReturnType<ReturnType<typeof prepare>['bind']>
  const batch = async (statements: Statement[]) => Promise.all(statements.map((statement) => statement.run()))
  return { sqlite, db: { prepare, batch } }
}

const realFetch = globalThis.fetch
let human = true
let verified: string[] = []
beforeEach(() => {
  human = true
  verified = []
  globalThis.fetch = (async (url: string, init: RequestInit) => {
    verified.push(`${url} ${String(init.body)}`)
    return Response.json({ success: human })
  }) as unknown as typeof fetch
})
afterEach(() => void (globalThis.fetch = realFetch))

function setup() {
  const { sqlite, db } = fakeD1()
  const env = { TYPING: db, TURNSTILE_SECRET: 'turnstile', IP_HASH_SECRET: 'salt' }
  const post = async (path: string, body: unknown, headers: Record<string, string> = {}) => {
    const request = new Request(`https://example.com/api/typing/${path}`, { method: 'POST', body: JSON.stringify(body) })
    const all = { origin: 'https://example.com', 'cf-connecting-ip': '203.0.113.7', ...headers }
    // Bun の Request は origin を付けられないので、読むところだけ差し替える
    return (await typingApi({ url: request.url, method: 'POST', headers: new Headers(all), text: () => request.text() } as Request, env)).status
  }
  const submission = (extra: object = {}) => ({
    id: crypto.randomUUID(),
    consentVersion: CONSENT_VERSION,
    os: 'windows',
    sentences: [model],
    robotToken: 'token',
    ...extra,
  })
  const rows = (table: string) => sqlite.query(`SELECT * FROM ${table}`).all() as Record<string, unknown>[]
  return { db, sqlite, post, submission, rows }
}

describe('受け取り', () => {
  test('決めたものだけを保存し、知らない項目と IP アドレスは残さない', async () => {
    const { post, submission, rows } = setup()
    const body = submission({ name: '山田', sentences: [{ ...model, memo: '山田' }] })
    expect(await post('send', body)).toBe(204)
    const [row] = rows('typing_records')
    expect(Object.keys(row!)).toEqual(['id', 'received_on', 'consent_version', 'os', 'sentences'])
    expect(JSON.parse(row!['sentences'] as string)).toEqual([model])
    expect(JSON.stringify([rows('typing_records'), rows('typing_senders')])).not.toMatch(/山田|203\.0\.113\.7/)
  })
  test('Turnstile を通らなければ、何も残さない', async () => {
    const { post, submission, rows } = setup()
    human = false
    expect(await post('send', submission())).toBe(403)
    expect([...rows('typing_records'), ...rows('typing_senders')]).toEqual([])
  })
  test('形の違うもの、古い同意、ほかのサイトからは受け取らず、Turnstile にも聞かない', async () => {
    const { post, submission, rows } = setup()
    const bad = [
      { id: 'x' },
      { consentVersion: '0.9' },
      { os: 'Windows 11' },
      { sentences: [] },
      { sentences: [model, model] },
      { sentences: [{ ...model, reading: 'ひみつ' }] },
      { sentences: [{ ...model, keys: [['Enter', 0, 1]] }] },
      { sentences: [{ ...model, keys: [['a', 5, 4]] }] },
      { sentences: [{ ...model, keys: [['a', 10_001, null]] }] },
      { robotToken: undefined },
    ]
    for (const extra of bad) expect(await post('send', submission(extra))).toBe(400)
    expect(await post('send', submission(), { origin: 'https://evil.example' })).toBe(403)
    expect(verified).toEqual([])
    expect(rows('typing_records')).toEqual([])
  })
  test('お手本とかけ離れた文は捨てる', async () => {
    const { post, submission, rows } = setup()
    const other = { reading: SENTENCES[1]!.reading, keys: [...'password'].map((key, i): KeyRecord => [key, i, null]) }
    expect(isFarFromModel(other)).toBe(true)
    expect(isFarFromModel(model)).toBe(false)
    expect(await post('send', submission({ sentences: [other] }))).toBe(400)
    expect(await post('send', submission({ sentences: [model, other] }))).toBe(204)
    expect(JSON.parse(rows('typing_records')[0]!['sentences'] as string)).toEqual([model])
  })
  test('同じところからは 10 分に 3 回まで。ほかのところからは送れる', async () => {
    const { post, submission, rows } = setup()
    const statuses = []
    for (let i = 0; i < 4; i++) statuses.push(await post('send', submission()))
    expect(statuses).toEqual([204, 204, 204, 429])
    expect(await post('send', submission(), { 'cf-connecting-ip': '203.0.113.8' })).toBe(204)
    expect(rows('typing_records')).toHaveLength(4)
  })
})

test('取り消すと、その番号の記録だけが消える', async () => {
  const { post, submission, rows } = setup()
  const [mine, other] = [submission(), submission()]
  await post('send', mine)
  await post('send', other)
  expect(await post('withdraw', { ids: ['%'] })).toBe(400)
  expect(await post('withdraw', { ids: [mine.id] })).toBe(204)
  expect(rows('typing_records').map(({ id }) => id)).toEqual([other.id])
})

test('IP アドレスのハッシュは 1 日、記録は 3 年で消える', async () => {
  const { db, sqlite, rows } = setup()
  const now = Date.parse('2030-01-10T12:00:00Z')
  const hour = 3_600_000
  for (const ago of [1, 22, 23, 30]) sqlite.query('INSERT INTO typing_senders VALUES (?, ?)').run('h', now - ago * hour)
  for (const day of ['2027-01-10', '2027-01-11', '2027-01-12', '2030-01-10'])
    sqlite.query("INSERT INTO typing_records VALUES (?, ?, '1.0', 'windows', '[]')").run(day, day)
  await purge(db, now)
  expect(rows('typing_senders')).toHaveLength(2)
  expect(rows('typing_records').map(({ id }) => id)).toEqual(['2027-01-12', '2030-01-10'])
})

test('IP アドレスのハッシュは、日が変わると別のものになる', async () => {
  const day = Date.parse('2027-01-01T12:00:00Z')
  const hash = await hashIp('203.0.113.7', 'salt', day)
  expect(hash).toMatch(/^[0-9a-f]{64}$/)
  expect(await hashIp('203.0.113.7', 'salt', day + 1000)).toBe(hash)
  expect(await hashIp('203.0.113.7', 'salt', day + 86_400_000)).not.toBe(hash)
  expect(await hashIp('203.0.113.7', 'other', day)).not.toBe(hash)
  expect(networkOf('2001:db8::1')).toBe('2001:db8:0:0')
  expect(networkOf('2001:0db8:0:0:1:2:3:4')).toBe('2001:db8:0:0')
})

test('OS は種類だけ', () => {
  expect(osName('Mozilla/5.0 (Windows NT 10.0; Win64; x64)')).toBe('windows')
  expect(osName('Mozilla/5.0 (Linux; Android 16)')).toBe('android')
  expect(osName('')).toBe('other')
})

test('押した時刻と離した時刻を、文をまたいでも記録する', () => {
  const keys = remainingKeys(buildKeyGraph(SENTENCES[0]!.reading), 0)
  let state = startRun()
  let now = 1000
  for (const key of keys) state = reduceRun(state, { type: 'key', key, now: (now += 100) })
  expect(state.index).toBe(1)
  state = reduceRun(state, { type: 'release', key: keys.at(-1)!, now: now + 40 })
  const [first] = state.total.sentences
  expect(first!.reading).toBe(SENTENCES[0]!.reading)
  expect(first!.keys[0]).toEqual([keys[0]!, 0, null])
  const last = (keys.length - 1) * 100
  expect(first!.keys.at(-1)).toEqual([keys.at(-1)!, last, last + 40])
})
