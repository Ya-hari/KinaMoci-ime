import { buildSiteData, REPOSITORY, type GitHubRelease } from '../shared/releases'

interface Env {
  ASSETS: Fetcher
  SITE_DATA: KVNamespace
  /** あれば使う(公開の情報を読むだけのトークン)。なくても動くが、GitHub の回数の制限にかかりやすい */
  GITHUB_TOKEN?: string
}

const DATA_KEY = 'releases'
const LOCK_KEY = 'refreshing'
const PAGE_SIZE = 100

async function fetchReleases(env: Env): Promise<GitHubRelease[]> {
  const headers: Record<string, string> = {
    accept: 'application/vnd.github+json',
    'user-agent': 'kinamoci-web',
    'x-github-api-version': '2022-11-28',
  }
  if (env.GITHUB_TOKEN) headers['authorization'] = `Bearer ${env.GITHUB_TOKEN}`

  const releases: GitHubRelease[] = []
  for (let page = 1; ; page++) {
    const response = await fetch(
      `https://api.github.com/repos/${REPOSITORY}/releases?per_page=${PAGE_SIZE}&page=${page}`,
      { headers },
    )
    if (!response.ok) throw new Error(`GitHub のリリースを読めませんでした: ${response.status}`)
    const items = await response.json<GitHubRelease[]>()
    releases.push(...items)
    if (items.length < PAGE_SIZE) return releases
  }
}

/** 読めなかったときは例外になり、前に保存したものが残る */
async function refresh(env: Env): Promise<void> {
  await env.SITE_DATA.put(DATA_KEY, JSON.stringify(buildSiteData(await fetchReleases(env))))
}

/** 公開してすぐ、最初の Cron が動く前だけ使う。続けて見られても、読みに行くのは 1 分に 1 回 */
async function refreshOnce(env: Env): Promise<void> {
  if (await env.SITE_DATA.get(LOCK_KEY)) return
  await env.SITE_DATA.put(LOCK_KEY, '1', { expirationTtl: 60 })
  await refresh(env)
}

export default {
  // トップだけがここに来る(wrangler.jsonc の run_worker_first)。保存してある情報を HTML に入れて返す
  async fetch(request, env, ctx) {
    // HTML が同じでも中の情報は変わるので、「変わっていない(304)」を返さないようにする
    const headers = new Headers(request.headers)
    headers.delete('if-none-match')
    headers.delete('if-modified-since')
    const page = await env.ASSETS.fetch(new Request(request.url, { method: request.method, headers }))
    if (!page.headers.get('content-type')?.startsWith('text/html')) return page

    const data = await env.SITE_DATA.get(DATA_KEY)
    const response = new Response(page.body, page)
    response.headers.delete('etag')
    response.headers.delete('last-modified')
    if (data === null) {
      ctx.waitUntil(refreshOnce(env))
      return response
    }
    return new HTMLRewriter()
      .on('script#site-data', {
        element(element) {
          element.setInnerContent(data.replaceAll('<', '\\u003c'), { html: true })
        },
      })
      .transform(response)
  },

  async scheduled(_controller, env) {
    await refresh(env)
  },
} satisfies ExportedHandler<Env>
