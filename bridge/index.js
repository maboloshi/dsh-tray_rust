/**
 * dsh-tray bridge.
 *
 * Hands the process-scoped login token to the dsh-tray Windows tray without
 * ever writing the token to disk: a pointer file carries only pid/pipe/port,
 * and the token travels through a local named pipe on request.
 *
 * `webApp.getAdvertisedUrl()` returns a clean URL. The only supported source
 * of a token URL is the `webserver/entry-url` emit, which the
 * authentication-token plugin answers with `BrowserAuth.authenticatedUrl`.
 */

import { createServer } from 'node:net'
import { mkdir, readdir, rename, rm, writeFile } from 'node:fs/promises'
import { homedir } from 'node:os'
import { join } from 'node:path'

export const name = 'dsh-tray-bridge'
export const inject = ['webServer', 'webApp']

const PROTOCOL = 1
// Poll quickly while the service starts, then keep retrying slowly forever:
// the web server or the token plugin may become ready well after startup.
const POLL_FAST_MS = 250
const POLL_FAST_ATTEMPTS = 240
const POLL_SLOW_MS = 2000
const REQUEST_LIMIT = 4096
const REQUEST_TIMEOUT_MS = 5000

/** Directory the tray scans. `DSH_TRAY_BRIDGE_DIR` overrides it for tests. */
export function pointerDir() {
  return process.env.DSH_TRAY_BRIDGE_DIR ?? join(homedir(), 'dsh-tray')
}

/** One pointer per service process; it never contains the token. */
export function pointerPath(pid = process.pid) {
  return join(pointerDir(), `${pid}.json`)
}

/** One pipe per service process, so a stale pointer cannot reach a new one. */
export function pipePath(pid = process.pid) {
  return `\\\\.\\pipe\\dsh-tray-bridge-v1-${pid}`
}

/** `kill(pid, 0)` only probes existence; EPERM means the process is there. */
function alive(pid) {
  try {
    process.kill(pid, 0)
    return true
  } catch (error) {
    return error?.code === 'EPERM'
  }
}

/**
 * `options` only overrides poll timings; the host passes no options, so the
 * defaults above are production behavior. Tests use it to reach the slow
 * phase quickly.
 */
export function apply(ctx, options = {}) {
  try {
    const bridge = new Bridge(ctx, options)
    ctx.effect(() => () => bridge.close())
    bridge.start()
  } catch (error) {
    process.stderr.write(`[dsh-tray-bridge] apply failed: ${error?.stack ?? error}\n`)
  }
}

class Bridge {
  constructor(ctx, options = {}) {
    this.ctx = ctx
    this.pid = process.pid
    this.pointer = pointerPath(this.pid)
    this.pipe = pipePath(this.pid)
    this.port = undefined
    this.url = undefined
    this.server = undefined
    this.timer = undefined
    this.closed = false
    this.fastMs = options.pollFastMs ?? POLL_FAST_MS
    this.fastAttempts = options.pollFastAttempts ?? POLL_FAST_ATTEMPTS
    this.slowMs = options.pollSlowMs ?? POLL_SLOW_MS
    this.slowAnnounced = false
  }

  start() {
    this.poll(0)
  }

  /** The token plugin answers the emit only once the server is listening. */
  poll(attempt) {
    if (this.closed) {
      return
    }
    if (this.tryServe()) {
      return
    }
    let delay
    if (attempt < this.fastAttempts) {
      delay = this.fastMs
    } else {
      delay = this.slowMs
      if (!this.slowAnnounced) {
        this.slowAnnounced = true
        process.stderr.write(
          `[dsh-tray-bridge] no login token available yet; ` +
            `retrying every ${this.slowMs}ms until the plugin unloads\n`,
        )
      }
    }
    this.timer = setTimeout(() => this.poll(attempt + 1), delay)
    this.timer.unref?.()
  }

  tryServe() {
    const port = this.ctx.webServer?.port
    if (typeof port !== 'number' || port <= 0) {
      return false
    }
    this.port = port
    const url = this.sessionUrl()
    if (!url) {
      return false
    }
    this.url = url
    this.serve()
    return true
  }

  serve() {
    const server = createServer((socket) => this.onConnection(socket))
    server.on('error', () => this.close())
    server.listen(this.pipe, () => {
      if (!this.closed) {
        this.writePointer().catch(() => this.close())
      }
    })
    this.server = server
  }

  /** Ask the host for the current token URL; never cache it anywhere. */
  sessionUrl() {
    try {
      const base = this.ctx.webApp.getAdvertisedUrl()
      const entries = []
      this.ctx.emit(this.ctx.webServer, 'webserver/entry-url', base, entries)
      for (const entry of entries) {
        const url = entry?.url
        if (typeof url === 'string' && url.includes('token=')) {
          return url
        }
      }
    } catch {
      // The service is not listening yet; the caller retries.
    }
    return undefined
  }

  onConnection(socket) {
    socket.setEncoding('utf8')
    socket.setTimeout(REQUEST_TIMEOUT_MS, () => socket.destroy())
    socket.on('error', () => socket.destroy())
    let data = ''
    socket.on('data', (chunk) => {
      data += chunk
      if (data.length > REQUEST_LIMIT) {
        socket.destroy()
        return
      }
      if (data.includes('\n')) {
        socket.end(`${JSON.stringify(this.reply(data))}\n`)
      }
    })
  }

  reply(text) {
    const line = text.split('\n', 1)[0].trim()
    let request
    try {
      request = JSON.parse(line)
    } catch {
      request = undefined
    }
    if (request?.v !== PROTOCOL || request?.cmd !== 'session') {
      return { v: PROTOCOL, ok: false, error: 'invalid request' }
    }
    const url = this.sessionUrl() ?? this.url
    if (!url) {
      return { v: PROTOCOL, ok: false, error: 'no login token available' }
    }
    return { v: PROTOCOL, ok: true, pid: this.pid, port: this.port, url }
  }

  async writePointer() {
    // Deliberately no profile/home: DSH_PROFILE in the environment can be
    // stale, and the tray identifies the instance by pid and port anyway.
    const record = {
      v: PROTOCOL,
      pid: this.pid,
      pipe: this.pipe,
      port: this.port,
      startedAt: new Date().toISOString(),
    }
    const text = `${JSON.stringify(record)}\n`
    await mkdir(pointerDir(), { recursive: true })
    await this.prune()
    const temp = `${this.pointer}.tmp`
    await writeFile(temp, text, 'utf8')
    await rename(temp, this.pointer)
  }

  /** Pointers of dead service processes would otherwise pile up forever. */
  async prune() {
    const dir = pointerDir()
    const names = await readdir(dir).catch(() => [])
    for (const name of names) {
      if (!name.endsWith('.json')) {
        continue
      }
      const pid = Number.parseInt(name, 10)
      if (!Number.isInteger(pid) || pid === this.pid || alive(pid)) {
        continue
      }
      await rm(join(dir, name), { force: true }).catch(() => undefined)
    }
  }

  close() {
    if (this.closed) {
      return Promise.resolve()
    }
    this.closed = true
    if (this.timer) {
      clearTimeout(this.timer)
    }
    const server = this.server
    const stopped = new Promise((resolve) => {
      if (!server) {
        resolve()
        return
      }
      server.close(() => resolve())
      server.closeAllConnections?.()
    })
    return Promise.all([stopped, rm(this.pointer, { force: true })]).then(
      () => undefined,
    )
  }
}
