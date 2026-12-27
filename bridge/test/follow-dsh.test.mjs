import assert from 'node:assert/strict'
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import test from 'node:test'

import {
  COMPAT_END,
  COMPAT_START,
  FILES,
  applyLocal,
  commitMessage,
  commitRange,
  compareVersions,
  compatibilityBlocks,
  distTagsUrl,
  planFor,
  readVerified,
  reportFailure,
  rewriteCompat,
  satisfies,
  widenRange,
} from '../scripts/follow-dsh.mjs'

const CURRENT_RANGE = '>=0.2.0-rc.1 <0.4.0-0'
const WIDENED_RANGE = '>=0.2.0-rc.1 <0.5.0-0'
const TAGS = {
  latest: '0.3.0-rc.4',
  next: '0.3.0-rc.5',
  alpha: '0.4.0-alpha.2',
}

function fixtureFiles(range = CURRENT_RANGE, verified = []) {
  const blocks = compatibilityBlocks(range)
  return new Map([
    [
      FILES.package,
      `${JSON.stringify(
        {
          name: 'dsh-tray-bridge',
          version: '0.1.1',
          private: true,
          type: 'module',
          engines: { node: '>=20', dsh: range },
        },
        null,
        2,
      )}\n`,
    ],
    [
      FILES.bridgeReadme,
      `# bridge\n\n${COMPAT_START}\n${blocks.bridgeReadme}\n${COMPAT_END}\n\ntail\n`,
    ],
    [
      FILES.rootReadme,
      `# root\n${COMPAT_START}\n${blocks.rootReadme}\n${COMPAT_END}\n`,
    ],
    [FILES.verified, `${JSON.stringify({ verified }, null, 2)}\n`],
  ])
}

function jsonResponse(data, status = 200) {
  return {
    ok: status >= 200 && status < 300,
    status,
    json: async () => data,
    text: async () => JSON.stringify(data),
  }
}

function rawResponse(text) {
  return {
    ok: true,
    status: 200,
    text: async () => text,
    json: async () => JSON.parse(text),
  }
}

test('compareVersions follows semver precedence', () => {
  assert.ok(compareVersions('0.4.0-0', '0.4.0-alpha.1') < 0)
  assert.ok(compareVersions('0.4.0-alpha.2', '0.4.0-alpha.10') < 0)
  assert.ok(compareVersions('0.4.0-beta.1', '0.4.0-rc.1') < 0)
  assert.ok(compareVersions('0.4.0-rc.1', '0.4.0') < 0)
  assert.equal(compareVersions('0.4.0', '0.4.0+build'), 0)
})

test('satisfies matches dsh includePrerelease behaviour', () => {
  assert.equal(satisfies('0.2.0-rc.1', CURRENT_RANGE), true)
  assert.equal(satisfies('0.3.0-alpha.1', CURRENT_RANGE), true)
  assert.equal(satisfies('0.3.9', CURRENT_RANGE), true)
  assert.equal(satisfies('0.4.0-alpha.1', CURRENT_RANGE), false)
  assert.equal(satisfies('0.2.0-alpha.1', CURRENT_RANGE), false)
  assert.equal(satisfies('0.4.0-alpha.1', WIDENED_RANGE), true)
})

test('widenRange accepts the whole minor line', () => {
  assert.equal(widenRange(CURRENT_RANGE, '0.4.0-alpha.2'), WIDENED_RANGE)
  assert.equal(widenRange(CURRENT_RANGE, '1.0.0'), '>=0.2.0-rc.1 <1.1.0-0')
  assert.throws(
    () => widenRange(CURRENT_RANGE, '0.3.0'),
    /below the current upper bound/,
  )
})

test('planFor picks the unverified alpha and widens the range once', () => {
  const plan = planFor({
    tags: TAGS,
    range: CURRENT_RANGE,
    verified: ['0.3.0-rc.4', '0.3.0-rc.5'],
  })
  assert.deepEqual(plan.candidates, ['0.4.0-alpha.2'])
  assert.deepEqual(plan.outside, ['0.4.0-alpha.2'])
  assert.deepEqual(plan.newVerified, ['0.4.0-alpha.2'])
  assert.equal(plan.needsUpdate, true)
  assert.equal(plan.needsCommit, true)
  assert.equal(plan.nextRange, WIDENED_RANGE)
})

test('planFor verifies an unverified in-range channel version without widening', () => {
  const plan = planFor({
    tags: {
      latest: '0.3.0-rc.4',
      next: '0.3.0-rc.5',
      alpha: '0.4.0-alpha.3',
    },
    range: WIDENED_RANGE,
    verified: ['0.3.0-rc.4', '0.3.0-rc.5'],
  })
  assert.deepEqual(plan.candidates, ['0.4.0-alpha.3'])
  assert.deepEqual(plan.outside, [])
  assert.deepEqual(plan.newVerified, ['0.4.0-alpha.3'])
  assert.equal(plan.needsUpdate, false)
  assert.equal(plan.needsCommit, true)
  assert.equal(plan.nextRange, WIDENED_RANGE)
})

test('planFor does nothing when every channel version is already verified', () => {
  const plan = planFor({
    tags: { latest: '0.3.0-rc.4', next: '0.3.0-rc.5' },
    range: CURRENT_RANGE,
    verified: ['0.3.0-rc.4', '0.3.0-rc.5'],
  })
  assert.deepEqual(plan.candidates, [])
  assert.deepEqual(plan.newVerified, [])
  assert.equal(plan.needsUpdate, false)
  assert.equal(plan.needsCommit, false)
})

test('planFor re-tests a requested verified version without committing', () => {
  const plan = planFor({
    tags: TAGS,
    range: WIDENED_RANGE,
    verified: ['0.3.0-rc.4', '0.3.0-rc.5', '0.4.0-alpha.2'],
    payloadVersions: ['0.4.0-alpha.2'],
  })
  assert.deepEqual(plan.candidates, ['0.4.0-alpha.2'])
  assert.deepEqual(plan.newVerified, [])
  assert.equal(plan.needsUpdate, false)
  assert.equal(plan.needsCommit, false)
})

test('planFor catches a newly published version below the accepted upper bound', () => {
  const plan = planFor({
    tags: {
      latest: '0.3.0-rc.4',
      next: '0.3.0-rc.5',
      alpha: '0.4.0-alpha.2',
      legacy: '0.3.5',
    },
    range: WIDENED_RANGE,
    verified: ['0.3.0-rc.4', '0.3.0-rc.5', '0.4.0-alpha.2'],
  })
  assert.deepEqual(plan.candidates, ['0.3.5'])
  assert.deepEqual(plan.newVerified, ['0.3.5'])
  assert.equal(plan.needsUpdate, false)
  assert.equal(plan.needsCommit, true)
})

test('planFor with explicit versions verifies only those versions', () => {
  const plan = planFor({
    tags: { latest: '0.3.0-rc.4', alpha: '0.4.0-alpha.3', next: '0.4.0-rc.1' },
    range: WIDENED_RANGE,
    verified: ['0.3.0-rc.4', '0.4.0-alpha.2'],
    payloadVersions: ['0.4.0-alpha.2', '0.4.0-alpha.3'],
  })
  assert.deepEqual(plan.candidates, ['0.4.0-alpha.2', '0.4.0-alpha.3'])
  assert.deepEqual(plan.newVerified, ['0.4.0-alpha.3'])
  assert.equal(plan.needsCommit, true)
})

test('planFor ignores versions below the lower bound and rejects invalid input', () => {
  const plan = planFor({
    tags: { legacy: '0.1.9', latest: '0.3.0-rc.4' },
    range: CURRENT_RANGE,
    payloadVersions: ['0.1.5'],
    verified: ['0.3.0-rc.4'],
  })
  assert.deepEqual(plan.candidates, [])
  assert.deepEqual(plan.ignored, ['0.1.5'])
  const tagPlan = planFor({
    tags: { legacy: '0.1.9', latest: '0.3.0-rc.4' },
    range: CURRENT_RANGE,
    verified: ['0.3.0-rc.4'],
  })
  assert.deepEqual(tagPlan.ignored, ['0.1.9'])
  assert.throws(
    () =>
      planFor({
        tags: TAGS,
        range: CURRENT_RANGE,
        payloadVersions: ['not-a-version'],
      }),
    /invalid version/,
  )
})

test('readVerified reads, sorts, and validates the state file', () => {
  const root = mkdtempSync(join(tmpdir(), 'follow-dsh-verified-'))
  try {
    mkdirSync(join(root, 'bridge'), { recursive: true })
    assert.deepEqual(readVerified(root), [])
    writeFileSync(
      join(root, FILES.verified),
      `${JSON.stringify({ verified: ['0.4.0-alpha.2', '0.3.0-rc.5', '0.3.0-rc.5'] })}\n`,
      'utf8',
    )
    assert.deepEqual(readVerified(root), ['0.3.0-rc.5', '0.4.0-alpha.2'])
  } finally {
    rmSync(root, { recursive: true, force: true })
  }
})

test('rewriteCompat updates the manifest, blocks, and verified state', () => {
  const files = fixtureFiles(CURRENT_RANGE, ['0.3.0-rc.4'])
  const changed = rewriteCompat({
    files,
    range: CURRENT_RANGE,
    nextRange: WIDENED_RANGE,
    candidates: ['0.3.0-rc.5', '0.4.0-alpha.2'],
  })
  assert.deepEqual([...changed.keys()].sort(), [
    'README.md',
    'bridge/README.md',
    'bridge/package.json',
    'bridge/verified-dsh.json',
  ])
  const manifest = JSON.parse(changed.get(FILES.package))
  assert.equal(manifest.engines.dsh, WIDENED_RANGE)
  assert.equal(manifest.engines.node, '>=20')
  assert.match(changed.get(FILES.package), /\n$/)

  const bridgeReadme = changed.get(FILES.bridgeReadme)
  assert.ok(bridgeReadme.includes(WIDENED_RANGE))
  assert.ok(bridgeReadme.includes('tail\n'))
  assert.equal(bridgeReadme.split(COMPAT_START).length, 2)
  assert.equal(bridgeReadme.split(COMPAT_END).length, 2)

  const rootReadme = changed.get(FILES.rootReadme)
  assert.ok(rootReadme.includes(WIDENED_RANGE))

  assert.deepEqual(JSON.parse(changed.get(FILES.verified)).verified, [
    '0.3.0-rc.4',
    '0.3.0-rc.5',
    '0.4.0-alpha.2',
  ])

  // Re-running against the updated files is a no-op.
  const updated = new Map([...files, ...changed])
  const second = rewriteCompat({
    files: updated,
    range: WIDENED_RANGE,
    nextRange: WIDENED_RANGE,
    candidates: ['0.3.0-rc.5', '0.4.0-alpha.2'],
  })
  assert.equal(second.size, 0)
})

test('rewriteCompat can record verified versions without changing the range', () => {
  const files = fixtureFiles(WIDENED_RANGE, ['0.3.0-rc.4'])
  const changed = rewriteCompat({
    files,
    range: WIDENED_RANGE,
    nextRange: WIDENED_RANGE,
    candidates: ['0.3.0-rc.5'],
  })
  assert.deepEqual([...changed.keys()], ['bridge/verified-dsh.json'])
  assert.deepEqual(JSON.parse(changed.get(FILES.verified)).verified, [
    '0.3.0-rc.4',
    '0.3.0-rc.5',
  ])
})

test('rewriteCompat rejects a mismatched or unmarked input', () => {
  assert.throws(
    () =>
      rewriteCompat({
        files: fixtureFiles('>=0.2.0-rc.1 <0.3.0-0'),
        range: CURRENT_RANGE,
        nextRange: WIDENED_RANGE,
        candidates: [],
      }),
    /engines\.dsh/,
  )
  const files = fixtureFiles()
  files.set(FILES.bridgeReadme, '# no markers\n')
  assert.throws(
    () =>
      rewriteCompat({
        files,
        range: CURRENT_RANGE,
        nextRange: WIDENED_RANGE,
        candidates: [],
      }),
    /missing/,
  )
})

test('applyLocal writes the fixture files and is idempotent', () => {
  const root = mkdtempSync(join(tmpdir(), 'follow-dsh-apply-'))
  try {
    const files = fixtureFiles(CURRENT_RANGE, ['0.3.0-rc.4'])
    for (const [path, content] of files) {
      const full = join(root, path)
      mkdirSync(join(full, '..'), { recursive: true })
      writeFileSync(full, content, 'utf8')
    }
    const plan = planFor({
      tags: TAGS,
      range: CURRENT_RANGE,
      verified: ['0.3.0-rc.4'],
    })
    const first = applyLocal(plan, root)
    assert.equal(first.changed, true)
    assert.equal(
      JSON.parse(readFileSync(join(root, FILES.package), 'utf8')).engines.dsh,
      WIDENED_RANGE,
    )
    assert.deepEqual(readVerified(root), [
      '0.3.0-rc.4',
      '0.3.0-rc.5',
      '0.4.0-alpha.2',
    ])
    const after = planFor({
      tags: TAGS,
      range: WIDENED_RANGE,
      verified: readVerified(root),
    })
    assert.equal(after.needsCommit, false)
    assert.equal(applyLocal(after, root).changed, false)
  } finally {
    rmSync(root, { recursive: true, force: true })
  }
})

test('distTagsUrl defaults to npmjs and allows a mirror override', () => {
  assert.match(distTagsUrl({}), /^https:\/\/registry\.npmjs\.org\//)
  assert.equal(
    distTagsUrl({ DSH_FOLLOW_DIST_TAGS_URL: 'https://registry.example/dist-tags' }),
    'https://registry.example/dist-tags',
  )
})

test('commitMessage uses fix for a widened range and chore for a plain verification', () => {
  assert.equal(
    commitMessage({
      needsUpdate: true,
      outside: ['0.4.0-alpha.2'],
      candidates: ['0.4.0-alpha.2'],
      newVerified: ['0.4.0-alpha.2'],
    }),
    'fix(bridge): support dsh 0.4.0-alpha.2',
  )
  assert.equal(
    commitMessage({
      needsUpdate: false,
      outside: [],
      candidates: ['0.4.0-alpha.3'],
      newVerified: ['0.4.0-alpha.3'],
    }),
    'chore(bridge): verify dsh 0.4.0-alpha.3',
  )
})

function githubFake(files, { refConflicts = 0 } = {}) {
  const calls = []
  let conflicts = refConflicts
  const fetchImpl = async (url, options = {}) => {
    const parsed = new URL(url)
    const method = options.method ?? 'GET'
    const path = decodeURIComponent(parsed.pathname)
    calls.push({ method, path, body: options.body ? JSON.parse(options.body) : undefined })
    if (path === '/repos/o/r' && method === 'GET') {
      return jsonResponse({ default_branch: 'main' })
    }
    if (path === '/repos/o/r/git/ref/heads/main' && method === 'GET') {
      return jsonResponse({ object: { sha: conflicts > 0 ? 'head-old' : 'head1' } })
    }
    if (path === '/repos/o/r/git/commits/head1' && method === 'GET') {
      return jsonResponse({ tree: { sha: 'tree1' } })
    }
    if (path.startsWith('/repos/o/r/contents/') && method === 'GET') {
      const file = path.slice('/repos/o/r/contents/'.length)
      const current = files.get(file)
      if (current === undefined) {
        return { ok: false, status: 404, text: async () => 'not found' }
      }
      return rawResponse(current)
    }
    if (path === '/repos/o/r/git/blobs' && method === 'POST') {
      assert.equal(options.body && JSON.parse(options.body).encoding, 'utf-8')
      return jsonResponse({ sha: `blob-${calls.length}` })
    }
    if (path === '/repos/o/r/git/trees' && method === 'POST') {
      return jsonResponse({ sha: 'tree2' })
    }
    if (path === '/repos/o/r/git/commits' && method === 'POST') {
      return jsonResponse({ sha: 'commit2' })
    }
    if (path === '/repos/o/r/git/refs/heads/main' && method === 'PATCH') {
      if (conflicts > 0) {
        conflicts -= 1
        return { ok: false, status: 422, text: async () => 'fast forward failed' }
      }
      return { ok: true, status: 200, text: async () => '' }
    }
    throw new Error(`unexpected request: ${method} ${path}`)
  }
  return { fetchImpl, calls }
}

function writePlan(plan) {
  const dir = mkdtempSync(join(tmpdir(), 'follow-dsh-plan-'))
  const path = join(dir, 'plan.json')
  writeFileSync(path, `${JSON.stringify(plan, null, 2)}\n`, 'utf8')
  return { dir, path }
}

test('commitRange commits the widened range and verified versions as a signed commit', async () => {
  const plan = planFor({
    tags: TAGS,
    range: CURRENT_RANGE,
    verified: ['0.3.0-rc.4'],
  })
  const { dir, path } = writePlan(plan)
  try {
    const files = fixtureFiles(CURRENT_RANGE, ['0.3.0-rc.4'])
    const { fetchImpl, calls } = githubFake(files)
    const result = await commitRange({
      env: {
        GITHUB_TOKEN: 'tok',
        GITHUB_REPOSITORY: 'o/r',
        BRIDGE_FOLLOW_PLAN: path,
      },
      fetchImpl,
      log: () => {},
    })
    assert.equal(result.changed, true)
    assert.equal(result.sha, 'commit2')

    const commitCall = calls.find(
      (call) => call.method === 'POST' && call.path === '/repos/o/r/git/commits',
    )
    assert.equal(commitCall.body.message, 'fix(bridge): support dsh 0.4.0-alpha.2')
    assert.deepEqual(commitCall.body.parents, ['head1'])
    assert.equal(commitCall.body.tree, 'tree2')
    assert.equal('author' in commitCall.body, false)
    assert.equal('committer' in commitCall.body, false)

    const treeCall = calls.find(
      (call) => call.method === 'POST' && call.path === '/repos/o/r/git/trees',
    )
    assert.equal(treeCall.body.base_tree, 'tree1')
    assert.deepEqual(
      treeCall.body.tree.map((entry) => entry.path).sort(),
      ['README.md', 'bridge/README.md', 'bridge/package.json', 'bridge/verified-dsh.json'],
    )

    const refCall = calls.find((call) => call.method === 'PATCH')
    assert.deepEqual(refCall.body, { sha: 'commit2', force: false })

    const blobCalls = calls.filter(
      (call) => call.method === 'POST' && call.path === '/repos/o/r/git/blobs',
    )
    assert.equal(blobCalls.length, 4)
    const contents = blobCalls.map((call) => JSON.parse(JSON.stringify(call.body.content)))
    assert.ok(contents.some((content) => content.includes('"0.3.0-rc.5"')))
    assert.ok(contents.some((content) => content.includes('"0.4.0-alpha.2"')))
  } finally {
    rmSync(dir, { recursive: true, force: true })
  }
})

test('commitRange records a newly verified in-range version with chore message', async () => {
  const plan = planFor({
    tags: { latest: '0.3.0-rc.4', next: '0.3.0-rc.5' },
    range: CURRENT_RANGE,
    verified: ['0.3.0-rc.4'],
  })
  assert.equal(plan.needsUpdate, false)
  const { dir, path } = writePlan(plan)
  try {
    const files = fixtureFiles(CURRENT_RANGE, ['0.3.0-rc.4'])
    const { fetchImpl, calls } = githubFake(files)
    const result = await commitRange({
      env: { GITHUB_TOKEN: 'tok', GITHUB_REPOSITORY: 'o/r', BRIDGE_FOLLOW_PLAN: path },
      fetchImpl,
      log: () => {},
    })
    assert.equal(result.changed, true)
    const commitCall = calls.find(
      (call) => call.method === 'POST' && call.path === '/repos/o/r/git/commits',
    )
    assert.equal(commitCall.body.message, 'chore(bridge): verify dsh 0.3.0-rc.5')
    const treeCall = calls.find(
      (call) => call.method === 'POST' && call.path === '/repos/o/r/git/trees',
    )
    assert.deepEqual(
      treeCall.body.tree.map((entry) => entry.path),
      ['bridge/verified-dsh.json'],
    )
  } finally {
    rmSync(dir, { recursive: true, force: true })
  }
})

test('commitRange skips when the remote state already matches the plan', async () => {
  const plan = planFor({
    tags: TAGS,
    range: CURRENT_RANGE,
    verified: ['0.3.0-rc.4'],
  })
  const { dir, path } = writePlan(plan)
  try {
    const files = fixtureFiles(WIDENED_RANGE, [
      '0.3.0-rc.4',
      '0.3.0-rc.5',
      '0.4.0-alpha.2',
    ])
    const { fetchImpl, calls } = githubFake(files)
    const result = await commitRange({
      env: { GITHUB_TOKEN: 'tok', GITHUB_REPOSITORY: 'o/r', BRIDGE_FOLLOW_PLAN: path },
      fetchImpl,
      log: () => {},
    })
    assert.equal(result.changed, false)
    assert.equal(calls.some((call) => call.method === 'PATCH'), false)
  } finally {
    rmSync(dir, { recursive: true, force: true })
  }
})

test('commitRange throws when the remote range diverged', async () => {
  const plan = planFor({
    tags: TAGS,
    range: CURRENT_RANGE,
    verified: ['0.3.0-rc.4'],
  })
  const { dir, path } = writePlan(plan)
  try {
    const files = fixtureFiles('>=0.2.0-rc.1 <0.3.0-0', ['0.3.0-rc.4'])
    const { fetchImpl } = githubFake(files)
    await assert.rejects(
      commitRange({
        env: { GITHUB_TOKEN: 'tok', GITHUB_REPOSITORY: 'o/r', BRIDGE_FOLLOW_PLAN: path },
        fetchImpl,
        log: () => {},
      }),
      /expected/,
    )
  } finally {
    rmSync(dir, { recursive: true, force: true })
  }
})

test('reportFailure opens one issue per failed candidate set', async () => {
  const plan = planFor({
    tags: TAGS,
    range: CURRENT_RANGE,
    payloadVersions: ['0.4.0-alpha.2'],
    verified: ['0.3.0-rc.4', '0.3.0-rc.5'],
  })
  const { dir, path } = writePlan(plan)
  const calls = []
  let existing = []
  const fetchImpl = async (url, options = {}) => {
    const parsed = new URL(url)
    const method = options.method ?? 'GET'
    calls.push({ method, path: parsed.pathname, body: options.body ? JSON.parse(options.body) : undefined })
    if (parsed.pathname === '/repos/o/r/issues' && method === 'GET') {
      return jsonResponse(existing)
    }
    if (parsed.pathname === '/repos/o/r/issues' && method === 'POST') {
      return jsonResponse({ number: 1 })
    }
    throw new Error(`unexpected ${method} ${parsed.pathname}`)
  }
  try {
    const env = {
      GITHUB_TOKEN: 'tok',
      GITHUB_REPOSITORY: 'o/r',
      GITHUB_SERVER_URL: 'https://github.com',
      GITHUB_RUN_ID: '42',
      BRIDGE_FOLLOW_PLAN: path,
    }
    await reportFailure({ env, fetchImpl, log: () => {} })
    const created = calls.find((call) => call.method === 'POST')
    assert.equal(created.body.title, 'bridge: dsh 0.4.0-alpha.2 compatibility check failed')
    assert.match(created.body.body, /actions\/runs\/42/)
    assert.match(created.body.body, /no compatibility range was committed/)
    assert.match(created.body.body, />=0\.2\.0-rc\.1 <0\.4\.0-0/)

    existing = [{ title: 'bridge: dsh 0.4.0-alpha.2 compatibility check failed' }]
    calls.length = 0
    await reportFailure({ env, fetchImpl, log: () => {} })
    assert.equal(calls.some((call) => call.method === 'POST'), false)
  } finally {
    rmSync(dir, { recursive: true, force: true })
  }
})
