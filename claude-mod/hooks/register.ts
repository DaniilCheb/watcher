import type { Register, EngineInterface, SessionRateLimit } from 'claude-code'

// Watcher reads this file to fill its Claude usage ring.
const FILE = 'Watcher/claude-usage.json'

// Watcher's data folder: %APPDATA% on Windows, XDG data on Linux, Application Support on macOS.
async function folder($: EngineInterface, home: string) {
  const appData = await $.env.get('APPDATA')
  if (appData) return appData
  const xdgData = await $.env.get('XDG_DATA_HOME')
  if (xdgData) return xdgData
  if (await $.env.get('XDG_RUNTIME_DIR')) return `${home}/.local/share`
  return `${home}/Library/Application Support`
}

async function save($: EngineInterface, windows: SessionRateLimit[]) {
  if (windows.length === 0) return
  const home = (await $.env.get('HOME')) ?? (await $.env.get('USERPROFILE'))
  if (!home) return
  const path = `${await folder($, home)}/${FILE}`
  const body = JSON.stringify({
    version: 1,
    recordedAt: new Date(await $.clock.now()).toISOString(),
    windows: windows.map(w => ({ kind: w.kind, percentUsed: w.percentUsed, resetsAt: w.resetsAt ?? null })),
  })
  // Write beside it, then swap, so Watcher never reads half a file.
  await $.fs.write(`${path}.tmp`, body)
  await $.fs.rename(`${path}.tmp`, path)
}

export const register: Register = on => {
  on('session.start', async ($, e, next) => {
    const started = await next(e)
    save($, (await $.session.usage()).rateLimits).catch(() => {})
    return started
  })

  on('session.measure', async ($, e, next) => {
    const result = await next(e)
    if (e.changed.includes('rateLimits')) await save($, e.rateLimits).catch(() => {})
    return result
  })
}
