/** Turnstile(Cloudflare の、ロボットでないかの確認)。「送る」を押したときにだけ読み込む */
const SCRIPT = 'https://challenges.cloudflare.com/turnstile/v0/api.js?render=explicit'

/** 公開してよい鍵(kinamoci.skyia.jp だけで使える)。手元では、いつも通るテスト用の鍵に替える */
const SITE_KEY: string = import.meta.env['VITE_TURNSTILE_SITE_KEY'] ?? '0x4AAAAAAG3C9q6PgIvpkoV3'

interface Turnstile {
  render(
    element: HTMLElement,
    options: {
      sitekey: string
      language: string
      theme: 'light' | 'dark' | 'auto'
      callback(token: string): void
      'error-callback'(): void
      'timeout-callback'(): void
    },
  ): string
  remove(id: string): void
}

let loading: Promise<Turnstile> | null = null

function load(): Promise<Turnstile> {
  loading ??= new Promise((done, fail) => {
    const script = document.createElement('script')
    script.src = SCRIPT
    script.onload = () => done((window as unknown as { turnstile: Turnstile }).turnstile)
    script.onerror = () => {
      loading = null
      script.remove()
      fail(new Error('Turnstile を読み込めませんでした'))
    }
    document.head.append(script)
  })
  return loading
}

/** 確認を出し、通ったら、サーバーで確かめるための札を返す */
export async function confirmHuman(element: HTMLElement): Promise<string> {
  const turnstile = await load()
  const theme = document.documentElement.dataset['theme']
  let id = ''
  try {
    return await new Promise<string>((done, fail) => {
      const failed = () => fail(new Error('確認できませんでした'))
      id = turnstile.render(element, {
        sitekey: SITE_KEY,
        language: 'ja',
        theme: theme === 'light' || theme === 'dark' ? theme : 'auto',
        callback: done,
        'error-callback': failed,
        'timeout-callback': failed,
      })
    })
  } finally {
    turnstile.remove(id)
  }
}
