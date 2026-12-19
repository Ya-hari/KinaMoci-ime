import { describe, expect, test } from 'bun:test'
import { createMarkdown } from '../shared/markdown'
import { buildSiteData, countDownloads, type GitHubRelease } from '../shared/releases'

const release = (tag: string, extra: Partial<GitHubRelease> = {}): GitHubRelease => ({
  tag_name: tag,
  draft: false,
  prerelease: false,
  published_at: '2026-12-18T16:00:00Z',
  html_url: `https://example.com/${tag}`,
  body: '',
  assets: [
    { name: `KinaMoci-${tag.slice(1)}-setup.exe`, size: 10, download_count: 3, browser_download_url: 'https://example.com/exe' },
    { name: `KinaMoci-${tag.slice(1)}-windows-x64.zip`, size: 20, download_count: 2, browser_download_url: 'https://example.com/zip' },
    { name: 'SHA256SUMS.txt', size: 1, download_count: 100, browser_download_url: 'https://example.com/sums' },
  ],
  ...extra,
})

const model: GitHubRelease = {
  ...release('lm-v1', { prerelease: true }),
  assets: [{ name: 'lm.zip', size: 1, download_count: 1000, browser_download_url: 'https://example.com/lm' }],
}

describe('ダウンロード数', () => {
  test('先行版は足し、辞書や言語モデルだけのリリースと、ハッシュは足さない', () => {
    expect(countDownloads([release('v0.6.0-alpha.1', { prerelease: true }), release('v0.5.0'), model])).toBe(10)
    expect(countDownloads([release('v0.5.0', { draft: true })])).toBe(0)
  })
})

describe('更新情報', () => {
  test('正式な版だけを、新しい順に 3 つ', () => {
    const at = (tag: string, published_at: string) => release(tag, { published_at })
    const { releases } = buildSiteData([
      at('v0.1.0', '2026-12-01T00:00:00Z'),
      at('v0.4.0', '2026-12-04T00:00:00Z'),
      release('v0.5.0-beta.1', { prerelease: true }),
      at('v0.2.0', '2026-12-02T00:00:00Z'),
      at('v0.3.0', '2026-12-03T00:00:00Z'),
      model,
    ])
    expect(releases.map(({ version }) => version)).toEqual(['0.4.0', '0.3.0', '0.2.0'])
  })
  test('日付は日本時間、ファイルとハッシュを分ける', () => {
    const [item] = buildSiteData([release('v0.5.0')]).releases
    expect(item).toMatchObject({ date: '2026.12.19', hashUrl: 'https://example.com/sums', provenanceUrl: null })
    expect(item!.files.map(({ format }) => format)).toEqual(['.exe', '.zip'])
  })
  test('要約は、紹介文か、最初の箇条書き', () => {
    const summary = (body: string) => buildSiteData([release('v0.5.0', { body })]).releases[0]!.summary
    expect(summary('# KinaMoci 0.5.0\n\n**紹介**です。\n\n## 新しいもの\n\n- あれ')).toBe('紹介です。')
    expect(summary('# KinaMoci 0.5.0\r\n\r\n## 直したもの\r\n\r\n- `直し` 1\r\n- 直し 2')).toBe('直し 1')
    expect(summary('')).toBe('')
  })
  test('本文の題は外し、節は h4 から、名前はリンクにする', () => {
    const [item] = buildSiteData([release('v0.5.0', { body: '# KinaMoci 0.5.0\n\n## 関わった人\n\n@Ya-hari a@b.example `@x`' })]).releases
    expect(item!.html).toBe(
      '<h4>関わった人</h4>\n<p><a href="https://github.com/Ya-hari">@Ya-hari</a> a@b.example <code>@x</code></p>\n',
    )
  })
})

describe('Markdown', () => {
  const render = (text: string) => createMarkdown({ headingShift: 0 }).parse(text) as string
  test('HTML と危ないリンクを動かさない', () => {
    expect(render('<script>alert(1)</script>')).not.toContain('<script')
    expect(render('a <img src=x onerror=alert(1)> b')).not.toContain('<img')
    expect(render('[x](javascript:alert(1))')).toBe('<p>x</p>\n')
    expect(render('<!-- メモ -->\n\n本文')).toBe('<p>本文</p>\n')
    expect(render('![絵](https://example.com/a.png)')).toBe('<p><a href="https://example.com/a.png">絵</a></p>\n')
  })
})
