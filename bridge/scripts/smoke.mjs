#!/usr/bin/env node
/**
 * Real-dsh smoke test for the tray bridge.
 *
 * For each version given as an argument (or in DSH_FOLLOW_CANDIDATES), install
 * that exact @deepseek-ai/dsh into a throwaway prefix, add this bridge to a
 * throwaway web profile, start `dsh web --no-open --port 0`, and check that:
 *
 *   - the bridge writes its token-free pointer file
 *   - the named pipe answers {"v":1,"cmd":"session"} with a token URL
 *
 * The token itself is never printed. Every temporary directory, profile, and
 * dsh process is per-version and removed afterwards unless --keep is passed.
 */

import { spawn } from 'node:child_process'
import {
  existsSync,
  mkdirSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  rmSync,
} from 'node:fs'
import { tmpdir } from 'node:os'
import { basename, dirname, join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import { createConnection } from 'node:net'
import { parseVersion } from './follow-dsh.mjs'

const BRIDGE_DIR = resolve(dirname(fileURLToPath(import.meta.url)), '..')
const DSH_PACKAGE = '@deepseek-ai/dsh'
const POINTER_WAIT_MS = Number(process.env.DSH_SMOKE_WAIT_MS ?? 180_000)
const PIPE_TIMEOUT_MS = 10_000

/** Never let a token reach the CI log, even in a failure excerpt. */
export function redact(text) {
  return String(text).replace(/token=[^&\s"'<>]+/g, 'token=<redacted>')
}

function delay(ms) {
  return new Promise((resolvePromise) => setTimeout(resolvePromise, ms))
}

function npmCliPath() {
  const nodeDir = dirname(process.execPath)
  const candidates = [
    join(nodeDir, 'node_modules', 'npm', 'bin', 'npm-cli.js'),
    join(nodeDir, '..', 'lib', 'node_modules', 'npm', 'bin', 'npm-cli.js'),
  ]
  const found = candidates.find((path) => existsSync(path))
  if (!found) {
    throw new Error(`cannot find npm-cli.js next to ${process.execPath}`)
  }
  return found
}

function cleanEnv() {
  const env = { ...process.env }
  for (const key of Object.keys(env)) {
    if (key.startsWith('DSH_')) {
      delete env[key]
    }
  }
  return env
}

function run(command, args, { env, cwd, label }) {
  return new Promise((resolvePromise, reject) => {
    const child = spawn(command, args, {
      env,
      cwd,
      stdio: ['ignore', 'pipe', 'pipe'],
      windowsHide: true,
    })
    let stdout = ''
    let stderr = ''
    child.stdout.setEncoding('utf8')
    child.stderr.setEncoding('utf8')
    child.stdout.on('data', (chunk) => {
      stdout += chunk
    })
    child.stderr.on('data', (chunk) => {
      stderr += chunk
    })
    child.on('error', reject)
    child.on('close', (code, signal) => {
      if (code === 0) {
        resolvePromise({ stdout, stderr })
        return
      }
      const excerpt = redact(`${stderr}\n${stdout}`.trim().slice(-4000))
      reject(new Error(`${label} exited with ${code ?? signal}: ${excerpt}`))
    })
  })
}

async function waitForPointer(dir, child, timeoutMs, output) {
  const deadline = Date.now() + timeoutMs
  while (Date.now() < deadline) {
    if (child.exitCode !== null || child.signalCode !== null) {
      throw new Error(
        `dsh web exited (${child.exitCode ?? child.signalCode}) before the bridge wrote a pointer: ${redact(output().slice(-4000))}`,
      )
    }
    let names = []
    try {
      names = readdirSync(dir)
    } catch {
      names = []
    }
    for (const name of names) {
      if (!name.endsWith('.json')) {
        continue
      }
      try {
        const record = JSON.parse(readFileSync(join(dir, name), 'utf8'))
        if (
          typeof record.pipe === 'string' &&
          record.pipe !== '' &&
          typeof record.pid === 'number' &&
          typeof record.port === 'number'
        ) {
          if (JSON.stringify(record).includes('token')) {
            throw new Error('bridge pointer unexpectedly contains a token')
          }
          return { record, file: name }
        }
      } catch (error) {
        if (error?.message === 'bridge pointer unexpectedly contains a token') {
          throw error
        }
        // The bridge writes a temp file and renames it; ignore partial files.
      }
    }
    await delay(200)
  }
  throw new Error(
    `timed out after ${timeoutMs}ms waiting for a bridge pointer: ${redact(output().slice(-4000))}`,
  )
}

function queryPipe(pipePath, timeoutMs) {
  return new Promise((resolvePromise, reject) => {
    const socket = createConnection(pipePath)
    let data = ''
    let settled = false
    const finish = (error, value) => {
      if (settled) {
        return
      }
      settled = true
      socket.destroy()
      if (error) {
        reject(error)
      } else {
        resolvePromise(value)
      }
    }
    const timer = setTimeout(
      () => finish(new Error('named pipe request timed out')),
      timeoutMs,
    )
    socket.setEncoding('utf8')
    socket.on('connect', () => {
      socket.write(`${JSON.stringify({ v: 1, cmd: 'session' })}\n`)
    })
    socket.on('data', (chunk) => {
      data += chunk
    })
    socket.on('end', () => {
      clearTimeout(timer)
      let reply
      try {
        reply = JSON.parse(data.trim())
      } catch {
        finish(
          new Error(`named pipe returned non-JSON: ${redact(data.slice(0, 500))}`),
        )
        return
      }
      finish(undefined, reply)
    })
    socket.on('error', (error) => {
      clearTimeout(timer)
      finish(error)
    })
  })
}

async function stopChild(child) {
  if (child.exitCode !== null || child.signalCode !== null) {
    return
  }
  child.kill()
  await new Promise((resolvePromise) => {
    const timer = setTimeout(() => {
      try {
        child.kill('SIGKILL')
      } catch {
        // Already gone.
      }
      resolvePromise()
    }, 5000)
    child.once('exit', () => {
      clearTimeout(timer)
      resolvePromise()
    })
  })
}

async function smokeVersion(version, { keep }) {
  parseVersion(version)
  const safe = version.replace(/[^\w.-]/g, '_')
  const root = mkdtempSync(join(tmpdir(), `bridge-smoke-${safe}-`))
  const home = join(root, 'home')
  const pointers = join(root, 'pointers')
  const prefix = join(root, 'dsh')
  mkdirSync(home, { recursive: true })
  mkdirSync(pointers, { recursive: true })
  const env = cleanEnv()
  env.DSH_HOME = home
  env.DSH_TRAY_BRIDGE_DIR = pointers
  env.npm_config_update_notifier = 'false'
  let child
  try {
    console.log(`[smoke] dsh ${version}: installing ${DSH_PACKAGE}@${version}`)
    await run(
      process.execPath,
      [
        npmCliPath(),
        'install',
        '--prefix',
        prefix,
        `${DSH_PACKAGE}@${version}`,
        '--no-audit',
        '--no-fund',
      ],
      { env, cwd: root, label: `npm install ${DSH_PACKAGE}@${version}` },
    )
    const bin = join(
      prefix,
      'node_modules',
      '@deepseek-ai',
      'dsh',
      'lib',
      'bin.js',
    )
    if (!existsSync(bin)) {
      throw new Error(`dsh entry not found after install: ${bin}`)
    }
    console.log(`[smoke] dsh ${version}: installing bridge into a fresh web profile`)
    await run(
      process.execPath,
      [bin, 'plugin', '--profile', 'web', 'add', BRIDGE_DIR],
      { env, cwd: root, label: 'dsh plugin add' },
    )
    child = spawn(
      process.execPath,
      [bin, 'web', '--no-open', '--port', '0'],
      {
        env,
        cwd: root,
        stdio: ['ignore', 'pipe', 'pipe'],
        windowsHide: true,
      },
    )
    let output = ''
    child.stdout.setEncoding('utf8')
    child.stderr.setEncoding('utf8')
    child.stdout.on('data', (chunk) => {
      output += chunk
    })
    child.stderr.on('data', (chunk) => {
      output += chunk
    })
    const { record } = await waitForPointer(
      pointers,
      child,
      POINTER_WAIT_MS,
      () => output,
    )
    const reply = await queryPipe(record.pipe, PIPE_TIMEOUT_MS)
    if (reply?.v !== 1 || reply?.ok !== true || typeof reply.url !== 'string') {
      throw new Error(
        `bridge did not answer with a session URL: ${redact(
          JSON.stringify({ v: reply?.v, ok: reply?.ok, error: reply?.error }),
        )}`,
      )
    }
    const url = new URL(reply.url)
    const token = url.searchParams.get('token')
    if (token === null || token === '') {
      throw new Error('bridge session URL has no token parameter')
    }
    if (reply.pid !== record.pid || reply.port !== record.port) {
      throw new Error(
        `bridge session identity mismatch: pointer pid=${record.pid} port=${record.port}, reply pid=${reply.pid} port=${reply.port}`,
      )
    }
    if (url.port !== '' && Number(url.port) !== record.port) {
      throw new Error(
        `bridge session URL port ${url.port} does not match pointer port ${record.port}`,
      )
    }
    console.log(
      `[smoke] dsh ${version}: OK (pid ${record.pid}, port ${record.port}, token redacted)`,
    )
  } catch (error) {
    console.error(
      `[smoke] dsh ${version}: FAILED: ${redact(error?.message ?? error)}`,
    )
    throw error
  } finally {
    if (child !== undefined) {
      await stopChild(child)
    }
    if (keep) {
      console.log(`[smoke] dsh ${version}: kept ${root}`)
    } else {
      rmSync(root, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 })
    }
  }
}

async function main(argv = process.argv.slice(2)) {
  const keep = argv.includes('--keep')
  let versions = argv.filter((argument) => !argument.startsWith('--'))
  if (versions.length === 1 && versions[0].includes(',')) {
    versions = versions[0].split(',')
  }
  versions = versions.map((version) => version.trim()).filter(Boolean)
  if (versions.length === 0) {
    versions = (process.env.DSH_FOLLOW_CANDIDATES ?? '')
      .split(',')
      .map((version) => version.trim())
      .filter(Boolean)
  }
  if (versions.length === 0) {
    console.log('[smoke] no dsh versions to verify')
    return
  }
  console.log(`[smoke] verifying bridge against dsh: ${versions.join(', ')}`)
  const failures = []
  for (const version of versions) {
    try {
      await smokeVersion(version, { keep })
    } catch (error) {
      failures.push({ version, message: redact(error?.message ?? error) })
    }
  }
  if (failures.length > 0) {
    for (const { version, message } of failures) {
      console.error(`[smoke] failed: dsh ${version}: ${message}`)
    }
    process.exitCode = 1
    return
  }
  console.log('[smoke] all versions passed')
}

const invokedPath = process.argv[1] ? resolve(process.argv[1]) : undefined
if (
  invokedPath !== undefined &&
  basename(invokedPath) === basename(fileURLToPath(import.meta.url))
) {
  main().catch((error) => {
    console.error(error?.stack ?? String(error))
    process.exitCode = 1
  })
}
