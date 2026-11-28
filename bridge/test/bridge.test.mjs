import assert from 'node:assert/strict'
import { connect } from 'node:net'
import { mkdtempSync, readFileSync, existsSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import test from 'node:test'

const dir = mkdtempSync(join(tmpdir(), 'dsh-tray-bridge-'))
process.env.DSH_TRAY_BRIDGE_DIR = dir

const { apply, pointerPath, pipePath } = await import('../index.js')

const TOKEN = 'test-token-0123456789'

/** A host context that behaves like the parts the bridge depends on. */
function mockContext({ listening = true, withToken = true } = {}) {
  const disposers = []
  const state = { withToken, attempts: 0 }
  const context = {
    webServer: { port: listening ? 39_876 : undefined },
    webApp: { getAdvertisedUrl: () => 'http://127.0.0.1:39876' },
    emit(_service, event, base, entries) {
      assert.equal(event, 'webserver/entry-url')
      state.attempts += 1
      if (state.withToken) {
        entries.push({ label: 'dsh web', url: `${base}/?token=${TOKEN}`, open: true })
      }
    },
    effect(execute) {
      const dispose = execute()
      disposers.push(dispose)
      return dispose
    },
  }
  return { context, disposers, state }
}

function waitFor(check, timeoutMs = 5000) {
  const started = Date.now()
  return new Promise((resolve, reject) => {
    const tick = () => {
      const value = check()
      if (value) {
        resolve(value)
        return
      }
      if (Date.now() - started > timeoutMs) {
        reject(new Error('timed out waiting for the bridge'))
        return
      }
      setTimeout(tick, 25)
    }
    tick()
  })
}

function ask(request) {
  return new Promise((resolve, reject) => {
    const socket = connect(pipePath())
    let data = ''
    socket.setEncoding('utf8')
    socket.on('connect', () => socket.write(`${request}\n`))
    socket.on('data', (chunk) => {
      data += chunk
      if (data.includes('\n')) {
        socket.end()
        resolve(JSON.parse(data.split('\n', 1)[0]))
      }
    })
    socket.on('error', reject)
  })
}

test('serves the token over the pipe without writing it to disk', async () => {
  const { context, disposers } = mockContext()
  apply(context)

  const pointer = await waitFor(() => {
    const path = pointerPath()
    return existsSync(path) ? path : undefined
  })
  const record = JSON.parse(readFileSync(pointer, 'utf8'))
  assert.equal(record.v, 1)
  assert.equal(record.pid, process.pid)
  assert.equal(record.port, 39_876)
  assert.equal(record.pipe, pipePath())
  assert.ok(!JSON.stringify(record).includes(TOKEN), 'pointer must not leak the token')

  const response = await ask(JSON.stringify({ v: 1, cmd: 'session' }))
  assert.equal(response.ok, true)
  assert.equal(response.pid, process.pid)
  assert.equal(response.url, `http://127.0.0.1:39876/?token=${TOKEN}`)

  for (const dispose of disposers) {
    await dispose()
  }
  assert.equal(existsSync(pointer), false, 'disposing removes the pointer')
  await assert.rejects(ask(JSON.stringify({ v: 1, cmd: 'session' })))
})

test('refuses commands other than session', async () => {
  const { context, disposers } = mockContext()
  apply(context)
  await waitFor(() => existsSync(pointerPath()))

  const response = await ask(JSON.stringify({ v: 1, cmd: 'open' }))
  assert.equal(response.ok, false)
  assert.equal(response.error, 'invalid request')

  const wrongVersion = await ask(JSON.stringify({ v: 2, cmd: 'session' }))
  assert.equal(wrongVersion.ok, false)

  for (const dispose of disposers) {
    await dispose()
  }
})

test('prunes pointers of dead service processes', async () => {
  const dir = process.env.DSH_TRAY_BRIDGE_DIR
  const stale = join(dir, '999999.json')
  writeFileSync(stale, '{"v":1,"pid":999999,"port":1,"pipe":"x"}\n')

  const { context, disposers } = mockContext()
  apply(context)
  await waitFor(() => existsSync(pointerPath()))

  await waitFor(() => !existsSync(stale))
  assert.equal(existsSync(stale), false, 'dead pointer is removed')

  for (const dispose of disposers) {
    await dispose()
  }
})

test('waits for the listener before serving', async () => {
  const { context, disposers } = mockContext({ listening: false })
  apply(context)

  assert.equal(existsSync(pointerPath()), false, 'no pointer before listen')
  context.webServer.port = 39_877
  await waitFor(() => existsSync(pointerPath()))

  const response = await ask(JSON.stringify({ v: 1, cmd: 'session' }))
  assert.equal(response.port, 39_877)
  assert.equal(response.ok, true)

  for (const dispose of disposers) {
    await dispose()
  }
})

test('keeps retrying slowly after the fast phase instead of giving up', async () => {
  const { context, disposers, state } = mockContext({ withToken: false })
  apply(context, { pollFastMs: 5, pollFastAttempts: 2, pollSlowMs: 20 })

  // Past the fast phase and several slow retries in; the old bridge gave up
  // here and stayed idle for the rest of its life.
  await waitFor(() => state.attempts > 2, 2000)
  assert.ok(state.attempts > 2, 'polling continued past the fast attempts')
  assert.equal(existsSync(pointerPath()), false, 'still idle while no token exists')

  state.withToken = true
  const pointer = await waitFor(() => existsSync(pointerPath()) ? pointerPath() : undefined)
  assert.ok(pointer, 'the slow retry serves once the token appears')

  const response = await ask(JSON.stringify({ v: 1, cmd: 'session' }))
  assert.equal(response.ok, true)
  assert.equal(response.port, 39_876)
  assert.equal(response.url, `http://127.0.0.1:39876/?token=${TOKEN}`)

  for (const dispose of disposers) {
    await dispose()
  }
})

test.after(() => {
  rmSync(dir, { recursive: true, force: true })
})
