import { align, mistakesOf, type Alignment } from './align'
import type { KeyRecord } from './record'
import type { TypingResult } from './result'
import { buildKeyGraph, type KeyGraph } from './romaji'
import { SECONDS_PER_SENTENCE, SENTENCES } from './sentences'

const LIMIT = SECONDS_PER_SENTENCE * 1000

/** 急ぎ打ちの 1 回分の状態。時刻は performance.now() の値 */
export interface Run {
  index: number
  graph: KeyGraph
  typed: string[]
  alignment: Alignment
  keys: KeyRecord[]
  /** 押したままのキーの、記録の場所 */
  held: Record<string, { sentence: number; position: number; at: number }>
  /** この文の時計が動き出した時刻。最初の文だけは、最初のキーを押すまで null */
  startedAt: number | null
  now: number
  /** 打ち終わった文の合計 */
  total: TypingResult
  finished: boolean
}

export type RunAction =
  | { type: 'key'; key: string; now: number }
  | { type: 'release'; key: string; now: number }
  | { type: 'tick'; now: number }
  | { type: 'restart' }

function sentenceAt(index: number): Pick<Run, 'index' | 'graph' | 'typed' | 'alignment' | 'keys'> {
  const graph = buildKeyGraph(SENTENCES[index]!.reading)
  return { index, graph, typed: [], alignment: { steps: [], node: 0 }, keys: [] }
}

export function startRun(): Run {
  return {
    ...sentenceAt(0),
    held: {},
    startedAt: null,
    now: 0,
    total: { mistakes: [], milliseconds: 0, kana: 0, sentences: [], sent: false },
    finished: false,
  }
}

/** この文を終えて、次へ進む(打ち切ったときも、時間が切れたときも) */
function nextSentence(run: Run, now: number): Run {
  const total: TypingResult = {
    mistakes: [...run.total.mistakes, ...mistakesOf(run.alignment.steps)],
    milliseconds: run.total.milliseconds + Math.min(LIMIT, now - (run.startedAt ?? now)),
    kana: run.total.kana + run.graph.kana[run.alignment.node]!,
    sentences: [...run.total.sentences, { reading: SENTENCES[run.index]!.reading, keys: run.keys }],
    sent: false,
  }
  if (run.index === SENTENCES.length - 1) return { ...run, total, finished: true }
  return { ...run, ...sentenceAt(run.index + 1), startedAt: now, now, total }
}

/** 離した時刻を書き足す。前の文の最後のキーを、次の文に入ってから離すことも多い */
function release(run: Run, key: string, now: number): Run {
  const pressed = run.held[key]
  if (!pressed) return run
  const { [key]: _, ...held } = run.held
  const written = (keys: KeyRecord[]) =>
    keys.map((record, i): KeyRecord =>
      i === pressed.position ? [record[0], record[1], record[1] + Math.round(now - pressed.at)] : record,
    )
  if (pressed.sentence === run.index) return { ...run, held, keys: written(run.keys) }
  const sentences = run.total.sentences.map((sentence, i) =>
    i === pressed.sentence ? { ...sentence, keys: written(sentence.keys) } : sentence,
  )
  return { ...run, held, total: { ...run.total, sentences } }
}

export function reduceRun(run: Run, action: RunAction): Run {
  if (action.type === 'restart') return startRun()
  if (run.finished) return run
  const { now } = action
  if (action.type === 'release') return release(run, action.key, now)
  if (run.startedAt !== null && now - run.startedAt >= LIMIT) return nextSentence(run, now)
  if (action.type === 'tick') return { ...run, now }

  const typed = [...run.typed, action.key]
  const startedAt = run.startedAt ?? now
  const next: Run = {
    ...run,
    typed,
    alignment: align(run.graph, typed),
    keys: [...run.keys, [action.key, Math.round(now - startedAt), null]],
    held: { ...run.held, [action.key]: { sentence: run.index, position: run.keys.length, at: now } },
    startedAt,
    now,
  }
  return next.alignment.node === next.graph.end ? nextSentence(next, now) : next
}

export function millisecondsLeft(run: Run): number {
  return run.startedAt === null ? LIMIT : Math.max(0, LIMIT - (run.now - run.startedAt))
}

export function mistakeCount(run: Run): number {
  return run.total.mistakes.length + (run.finished ? 0 : mistakesOf(run.alignment.steps).length)
}
