import type { Token, Tokens } from 'marked'
import { createMarkdown, plainText } from './markdown.ts'

export const REPOSITORY = 'Ya-hari/KinaMoci-ime'
export const REPOSITORY_URL = `https://github.com/${REPOSITORY}`

/** トップに出す更新情報の数 */
const SHOWN_RELEASES = 3

export type Platform = 'windows' | 'macos' | 'linux'

export interface ReleaseFile {
  url: string
  size: number
  platform: Platform
  /** 画面に出す形式の名前(.exe など) */
  format: string
}

export interface Release {
  version: string
  /** 日本時間の日付(2026.12.18) */
  date: string
  summary: string
  /** 本文(Markdown から作った HTML) */
  html: string
  url: string
  files: ReleaseFile[]
  hashUrl: string | null
  provenanceUrl: string | null
}

export interface SiteData {
  /** setup.exe と zip の、累計のダウンロード数 */
  downloads: number
  releases: Release[]
}

/** GitHub の API が返すもののうち、使うところだけ */
export interface GitHubRelease {
  tag_name: string
  draft: boolean
  prerelease: boolean
  published_at: string | null
  html_url: string
  body: string | null
  assets: { name: string; size: number; download_count: number; browser_download_url: string }[]
}

/** 将来のファイルも、足されたらそのまま並ぶように、形式と OS の組を決めておく */
const FORMATS: { pattern: RegExp; platform: Platform; format: string }[] = [
  { pattern: /-setup\.exe$/i, platform: 'windows', format: '.exe' },
  { pattern: /-windows-[^/]*\.zip$/i, platform: 'windows', format: '.zip' },
  { pattern: /\.dmg$/i, platform: 'macos', format: '.dmg' },
  { pattern: /\.deb$/i, platform: 'linux', format: '.deb' },
  { pattern: /\.rpm$/i, platform: 'linux', format: '.rpm' },
  { pattern: /\.AppImage$/i, platform: 'linux', format: 'AppImage' },
]

/** KinaMoci 本体のリリースか(辞書や言語モデルだけのリリースは、タグが v<数字> で始まらない) */
export function isAppRelease(release: GitHubRelease): boolean {
  return !release.draft && /^v\d+\.\d+\.\d+/.test(release.tag_name)
}

export function countDownloads(releases: readonly GitHubRelease[]): number {
  return releases
    .filter(isAppRelease)
    .flatMap((release) => release.assets)
    .filter((asset) => /(-setup\.exe|\.zip)$/i.test(asset.name))
    .reduce((sum, asset) => sum + asset.download_count, 0)
}

function japanDate(iso: string): string {
  return new Date(Date.parse(iso) + 9 * 60 * 60 * 1000).toISOString().slice(0, 10).replaceAll('-', '.')
}

/** 最初の節より前の文。なければ、最初の箇条書きの 1 つ目 */
function summarize(tokens: readonly Token[]): string {
  const firstHeading = tokens.findIndex((token) => token.type === 'heading')
  const intro = tokens
    .slice(0, firstHeading === -1 ? undefined : firstHeading)
    .find((token) => token.type === 'paragraph') as Tokens.Paragraph | undefined
  if (intro) return plainText(intro.tokens).trim()
  const list = tokens.find((token) => token.type === 'list') as Tokens.List | undefined
  return plainText(list?.items[0]?.tokens ?? []).trim()
}

function toRelease(release: GitHubRelease): Release {
  // カードの見出しが h3(版)なので、本文の節(##)は h4 から始める
  const marked = createMarkdown({ headingShift: 2, breaks: true, mentions: true })
  const tokens = marked.lexer(release.body ?? '')
  // 先頭の「KinaMoci 0.5.2」は、カードの見出しと同じなので外す
  const first = tokens.findIndex((token) => token.type !== 'space')
  const title = tokens[first]
  if (title?.type === 'heading' && /^KinaMoci\b/.test(String(title['text']))) tokens.splice(0, first + 1)

  const asset = (pattern: RegExp) =>
    release.assets.find(({ name }) => pattern.test(name))?.browser_download_url ?? null
  return {
    version: release.tag_name.slice(1),
    date: japanDate(release.published_at ?? new Date(0).toISOString()),
    summary: summarize(tokens),
    html: marked.parser(tokens),
    url: release.html_url,
    files: FORMATS.flatMap(({ pattern, platform, format }) =>
      release.assets
        .filter(({ name }) => pattern.test(name))
        .map(({ size, browser_download_url: url }) => ({ url, size, platform, format })),
    ),
    hashUrl: asset(/^SHA256SUMS\.txt$/),
    provenanceUrl: asset(/\.sigstore\.json$/),
  }
}

export function buildSiteData(releases: readonly GitHubRelease[]): SiteData {
  const shown = releases
    .filter((release) => isAppRelease(release) && !release.prerelease && release.published_at !== null)
    .sort((a, b) => Date.parse(b.published_at!) - Date.parse(a.published_at!))
    .slice(0, SHOWN_RELEASES)
  return { downloads: countDownloads(releases), releases: shown.map(toRelease) }
}
