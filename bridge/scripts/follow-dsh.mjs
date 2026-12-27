#!/usr/bin/env node
/**
 * Follow dsh releases for the tray bridge.
 *
 * `.github/workflows/bridge-follow.yml` runs this script on a manual
 * `workflow_dispatch` trigger with the dsh version(s) to verify. npm hooks are
 * not involved: the npm registry retired them in 2024.
 *
 *   plan     read npm dist-tags, the verified-version state, and any manually
 *            requested versions; decide what to verify and whether
 *            `engines.dsh` must be widened; sets step outputs
 *   apply    write the candidate range and verified state into this checkout
 *            before the smoke test (dsh checks `engines.dsh` at install time)
 *   commit   create the update through the GitHub API, so GitHub signs it and
 *            no GPG key has to live in the repository secrets
 *   report   open (or reuse) an issue when a compatibility check fails
 */

import { appendFileSync, existsSync, readFileSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { basename, dirname, join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'

const BRIDGE_DIR = resolve(dirname(fileURLToPath(import.meta.url)), '..')
const REPO_DIR = resolve(BRIDGE_DIR, '..')

export const DSH_PACKAGE = '@deepseek-ai/dsh'
export const DIST_TAGS_URL =
  'https://registry.npmjs.org/-/package/@deepseek-ai/dsh/dist-tags'
export const COMPAT_START = '<!-- bridge-compat:start -->'
export const COMPAT_END = '<!-- bridge-compat:end -->'

const GITHUB_API = 'https://api.github.com'

/** Files the follow workflow rewrites; paths relative to the repository root. */
export const FILES = {
  package: 'bridge/package.json',
  bridgeReadme: 'bridge/README.md',
  rootReadme: 'README.md',
  verified: 'bridge/verified-dsh.json',
}

const VERSION_PATTERN =
  /^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)(?:-([0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*))?(?:\+[0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*)?$/

export function parseVersion(text) {
  const match = VERSION_PATTERN.exec(text)
  if (!match) {
    throw new Error(`invalid version: ${text}`)
  }
  return {
    major: Number(match[1]),
    minor: Number(match[2]),
    patch: Number(match[3]),
    prerelease: match[4] ? match[4].split('.') : [],
  }
}

function comparePrerelease(left, right) {
  if (left.length === 0 && right.length === 0) {
    return 0
  }
  if (left.length === 0) {
    return 1
  }
  if (right.length === 0) {
    return -1
  }
  const length = Math.max(left.length, right.length)
  for (let index = 0; index < length; index += 1) {
    if (index >= left.length) {
      return -1
    }
    if (index >= right.length) {
      return 1
    }
    const a = left[index]
    const b = right[index]
    const aNumeric = /^\d+$/.test(a)
    const bNumeric = /^\d+$/.test(b)
    if (aNumeric && bNumeric) {
      const difference = Number(a) - Number(b)
      if (difference !== 0) {
        return Math.sign(difference)
      }
      continue
    }
    if (aNumeric !== bNumeric) {
      return aNumeric ? -1 : 1
    }
    if (a !== b) {
      return a < b ? -1 : 1
    }
  }
  return 0
}

export function compareVersions(left, right) {
  const a = typeof left === 'string' ? parseVersion(left) : left
  const b = typeof right === 'string' ? parseVersion(right) : right
  for (const key of ['major', 'minor', 'patch']) {
    if (a[key] !== b[key]) {
      return Math.sign(a[key] - b[key])
    }
  }
  return comparePrerelease(a.prerelease, b.prerelease)
}

/**
 * Only the comparator forms the bridge range uses (`>=`, `<`) plus the usual
 * neighbours are supported; anything else fails loudly instead of guessing.
 */
export function parseRange(range) {
  const text = range.trim()
  if (text === '') {
    throw new Error('empty version range')
  }
  return text.split(/\s+/).map((token) => {
    const match = /^(>=|<=|>|<|=)?(.+)$/.exec(token)
    if (match === null) {
      throw new Error(`unsupported version range: ${range}`)
    }
    return {
      raw: token,
      operator: match[1] ?? '=',
      version: parseVersion(match[2]),
    }
  })
}

/**
 * dsh evaluates `engines.dsh` with `semver.satisfies(version, range, {
 * includePrerelease: true })` (verified in dsh 0.4.0-alpha.1's app-boot), so
 * plain comparator ordering decides: prereleases are not excluded by tuple.
 */
export function satisfies(version, range) {
  const candidate =
    typeof version === 'string' ? parseVersion(version) : version
  return parseRange(range).every(({ operator, version: bound }) => {
    const order = compareVersions(candidate, bound)
    switch (operator) {
      case '>=':
        return order >= 0
      case '>':
        return order > 0
      case '<=':
        return order <= 0
      case '<':
        return order < 0
      default:
        return order === 0
    }
  })
}

/** Accept the whole minor line that contains `version`, e.g. 0.4.x via <0.5.0-0. */
export function widenRange(range, version) {
  const comparators = parseRange(range)
  const uppers = comparators.filter(({ operator }) => operator === '<')
  if (uppers.length !== 1) {
    throw new Error(`range needs exactly one upper bound: ${range}`)
  }
  const candidate = parseVersion(version)
  const nextUpper = `${candidate.major}.${candidate.minor + 1}.0-0`
  if (compareVersions(nextUpper, uppers[0].version) <= 0) {
    throw new Error(`${version} is below the current upper bound of ${range}`)
  }
  return comparators
    .map(({ raw, operator }) => (operator === '<' ? `<${nextUpper}` : raw))
    .join(' ')
}

/**
 * Decide what to verify and which range would accept it. Every version in the
 * npm dist-tags is considered, which covers the alpha/next/latest channels and
 * any tag added later. A channel version is verified once (tracked in
 * `verified`), and a version outside the current range is always verified so a
 * widened range is only committed after a passing test.
 */
export function planFor({
  tags,
  range,
  payloadVersions = [],
  verified = [],
}) {
  if (tags === null || typeof tags !== 'object') {
    throw new Error('dist-tags response is not an object')
  }
  const comparators = parseRange(range)
  const lower = comparators.find(({ operator }) => operator === '>=')
  const belowLower = (version) =>
    lower !== undefined && compareVersions(version, lower.version) < 0
  const verifiedSet = new Set(verified)
  for (const version of verifiedSet) {
    parseVersion(version)
  }

  const candidates = new Set()
  const ignored = new Set()

  for (const requested of payloadVersions) {
    parseVersion(requested)
    if (belowLower(requested)) {
      ignored.add(requested)
    } else {
      candidates.add(requested)
    }
  }

  // With an explicit version list, verify only those versions so a manual run
  // stays predictable. Without one, verify every unverified channel version.
  if (payloadVersions.length === 0) {
    for (const value of Object.values(tags)) {
      if (typeof value !== 'string') {
        continue
      }
      try {
        parseVersion(value)
      } catch {
        continue
      }
      if (belowLower(value)) {
        ignored.add(value)
        continue
      }
      if (!verifiedSet.has(value) || !satisfies(value, range)) {
        candidates.add(value)
      }
    }
  }

  const ordered = [...candidates].sort(compareVersions)
  const outside = ordered.filter((version) => !satisfies(version, range))
  const needsUpdate = outside.length > 0
  const nextRange = needsUpdate ? widenRange(range, outside.at(-1)) : range
  const newVerified = ordered.filter((version) => !verifiedSet.has(version))
  const needsCommit = needsUpdate || newVerified.length > 0
  for (const version of ordered) {
    if (!satisfies(version, nextRange)) {
      throw new Error(`${version} would not be accepted by ${nextRange}`)
    }
  }
  return {
    range,
    nextRange,
    needsUpdate,
    needsCommit,
    candidates: ordered,
    outside,
    newVerified,
    ignored: [...ignored],
    tags,
  }
}

export function compatibilityBlocks(range) {
  return {
    bridgeReadme: [
      `\`engines.dsh\` accepts \`${range}\`. Run the \`bridge-follow\` workflow`,
      '(`.github/workflows/bridge-follow.yml`) manually with a dsh version to',
      'verify the bridge against it (unit tests plus a real `dsh web` smoke',
      'test). A version that breaks the host API fails the check and is not',
      'committed.',
    ].join('\n'),
    rootReadme: [
      `桥接插件的 \`engines.dsh\` 当前接受 \`${range}\`；新增 dsh 版本时在 GitHub Actions`,
      '手动运行 `bridge-follow` 并填入版本号即可验证，通过才提交已验证状态。',
    ].join('\n'),
  }
}

export function replaceCompatBlock(text, block, path) {
  const start = text.indexOf(COMPAT_START)
  const end = text.indexOf(COMPAT_END)
  if (start === -1 || end === -1 || end < start) {
    throw new Error(`${path}: missing ${COMPAT_START} / ${COMPAT_END} markers`)
  }
  // Keep exactly one blank-free line layout around the markers so the block
  // can be replaced idempotently on every follow run.
  return (
    `${text.slice(0, start + COMPAT_START.length)}\n` +
    `${block}\n` +
    text.slice(end)
  )
}

/**
 * Rewrite the bridge manifest, both README compatibility blocks, and (when
 * `candidates` is an array) add those verified versions to the state file.
 * `files` maps repository-relative paths to their current text; only changed
 * paths are returned, so a run with nothing new produces no commit.
 */
export function rewriteCompat({ files, range, nextRange, candidates }) {
  const changed = new Map()
  const packageText = files.get(FILES.package)
  const manifest = JSON.parse(packageText)
  if (manifest?.engines?.dsh !== range) {
    throw new Error(
      `${FILES.package} engines.dsh is ${JSON.stringify(manifest?.engines?.dsh)}, expected ${JSON.stringify(range)}`,
    )
  }
  if (range !== nextRange) {
    manifest.engines.dsh = nextRange
    const updated = `${JSON.stringify(manifest, null, 2)}\n`
    if (updated !== packageText) {
      changed.set(FILES.package, updated)
    }
  }
  const blocks = compatibilityBlocks(nextRange)
  for (const [key, path] of [
    ['bridgeReadme', FILES.bridgeReadme],
    ['rootReadme', FILES.rootReadme],
  ]) {
    const before = files.get(path)
    const after = replaceCompatBlock(before, blocks[key], path)
    if (after !== before) {
      changed.set(path, after)
    }
  }
  if (Array.isArray(candidates)) {
    const before = files.get(FILES.verified) ?? verifiedText([])
    const parsed = JSON.parse(before)
    const existing = Array.isArray(parsed?.verified) ? parsed.verified : []
    for (const version of existing) {
      parseVersion(version)
    }
    const after = verifiedText([...existing, ...candidates])
    if (after !== before) {
      changed.set(FILES.verified, after)
    }
  }
  return changed
}

function verifiedText(versions) {
  return `${JSON.stringify(
    { verified: [...new Set(versions)].sort(compareVersions) },
    null,
    2,
  )}\n`
}

export function readVerified(rootDir = REPO_DIR) {
  const path = join(rootDir, FILES.verified)
  if (!existsSync(path)) {
    return []
  }
  const parsed = JSON.parse(readFileSync(path, 'utf8'))
  const versions = Array.isArray(parsed?.verified) ? parsed.verified : []
  for (const version of versions) {
    parseVersion(version)
  }
  return [...new Set(versions)].sort(compareVersions)
}

export function commitMessage(plan) {
  if (plan.needsUpdate) {
    return `fix(bridge): support dsh ${plan.outside.join(', ')}`
  }
  const versions =
    plan.newVerified?.length > 0 ? plan.newVerified : plan.candidates
  return `chore(bridge): verify dsh ${versions.join(', ')}`
}

export function readCurrentRange(rootDir = REPO_DIR) {
  const manifest = JSON.parse(
    readFileSync(join(rootDir, FILES.package), 'utf8'),
  )
  const range = manifest?.engines?.dsh
  if (typeof range !== 'string') {
    throw new Error(`${FILES.package} has no engines.dsh string`)
  }
  return range
}

function planPath(env = process.env) {
  return (
    env.BRIDGE_FOLLOW_PLAN ??
    join(env.RUNNER_TEMP ?? tmpdir(), 'bridge-follow-plan.json')
  )
}

function savePlan(plan, env) {
  writeFileSync(planPath(env), `${JSON.stringify(plan, null, 2)}\n`, 'utf8')
}

function loadPlan(env) {
  const path = planPath(env)
  if (!existsSync(path)) {
    throw new Error(`plan file not found: ${path}`)
  }
  return JSON.parse(readFileSync(path, 'utf8'))
}

export function setOutputs(values, env = process.env) {
  if (!env.GITHUB_OUTPUT) {
    return
  }
  const lines = Object.entries(values)
    .map(([key, value]) => `${key}=${value}\n`)
    .join('')
  appendFileSync(env.GITHUB_OUTPUT, lines, 'utf8')
}

export function distTagsUrl(env = process.env) {
  return env.DSH_FOLLOW_DIST_TAGS_URL || DIST_TAGS_URL
}

export async function fetchDistTags(fetchImpl = fetch, env = process.env) {
  const response = await fetchImpl(distTagsUrl(env), {
    headers: {
      Accept: 'application/json',
      'User-Agent': 'dsh-tray-bridge-follow',
    },
  })
  if (!response.ok) {
    throw new Error(`npm dist-tags request failed with ${response.status}`)
  }
  return response.json()
}

export function applyLocal(plan, rootDir = REPO_DIR) {
  if (!plan.needsCommit) {
    return { changed: false, files: [] }
  }
  const files = new Map(
    Object.values(FILES).map((path) => [
      path,
      readFileSync(join(rootDir, path), 'utf8'),
    ]),
  )
  const changed = rewriteCompat({
    files,
    range: plan.range,
    nextRange: plan.nextRange,
    candidates: plan.candidates,
  })
  for (const [path, content] of changed) {
    writeFileSync(join(rootDir, path), content, 'utf8')
  }
  return { changed: changed.size > 0, files: [...changed.keys()] }
}

function githubIdentity(env) {
  if (!env.GITHUB_TOKEN) {
    throw new Error('GITHUB_TOKEN is missing')
  }
  if (!env.GITHUB_REPOSITORY) {
    throw new Error('GITHUB_REPOSITORY is missing')
  }
  return { token: env.GITHUB_TOKEN, repository: env.GITHUB_REPOSITORY }
}

function apiHeaders(token, extra = {}) {
  return {
    Authorization: `Bearer ${token}`,
    Accept: 'application/vnd.github+json',
    'X-GitHub-Api-Version': '2022-11-28',
    'User-Agent': 'dsh-tray-bridge-follow',
    ...extra,
  }
}

async function githubRequest(fetchImpl, token, method, path, body) {
  return fetchImpl(`${GITHUB_API}${path}`, {
    method,
    headers: apiHeaders(
      token,
      body === undefined ? {} : { 'Content-Type': 'application/json' },
    ),
    body: body === undefined ? undefined : JSON.stringify(body),
  })
}

async function githubJson(fetchImpl, token, method, path, body) {
  const response = await githubRequest(fetchImpl, token, method, path, body)
  if (!response.ok) {
    throw new Error(
      `GitHub ${method} ${path} failed with ${response.status}: ${await response.text()}`,
    )
  }
  return response.json()
}

async function fetchRemoteFile(
  fetchImpl,
  token,
  repository,
  path,
  ref,
  missing,
) {
  const encoded = path.split('/').map(encodeURIComponent).join('/')
  const response = await fetchImpl(
    `${GITHUB_API}/repos/${repository}/contents/${encoded}?ref=${ref}`,
    {
      headers: apiHeaders(token, { Accept: 'application/vnd.github.raw+json' }),
    },
  )
  if (!response.ok) {
    if (response.status === 404 && missing !== undefined) {
      return missing
    }
    throw new Error(
      `GitHub reading ${path} failed with ${response.status}: ${await response.text()}`,
    )
  }
  return response.text()
}

/**
 * Commit the compatibility update (widened range and/or newly verified
 * versions) on the repository's default branch through the Git Data API.
 * Author and committer are deliberately omitted: a request made with the
 * workflow token and no custom identity is signed by GitHub, keeping the
 * repository's verified-commit history without storing a GPG key.
 */
export async function commitRange({
  env = process.env,
  fetchImpl = fetch,
  log = console.log,
} = {}) {
  const { token, repository } = githubIdentity(env)
  const plan = loadPlan(env)
  if (!plan.needsCommit) {
    log('no compatibility update to commit')
    return { changed: false }
  }
  const repoInfo = await githubJson(
    fetchImpl,
    token,
    'GET',
    `/repos/${repository}`,
  )
  const branch = repoInfo.default_branch
  const refPath = `/repos/${repository}/git/ref/heads/${encodeURIComponent(branch)}`
  for (let attempt = 1; attempt <= 3; attempt += 1) {
    const ref = await githubJson(fetchImpl, token, 'GET', refPath)
    const head = ref.object.sha
    const headCommit = await githubJson(
      fetchImpl,
      token,
      'GET',
      `/repos/${repository}/git/commits/${head}`,
    )
    const files = new Map()
    for (const path of Object.values(FILES)) {
      files.set(
        path,
        await fetchRemoteFile(
          fetchImpl,
          token,
          repository,
          path,
          head,
          path === FILES.verified ? verifiedText([]) : undefined,
        ),
      )
    }
    const remoteRange = JSON.parse(files.get(FILES.package)).engines.dsh
    if (remoteRange !== plan.range && remoteRange !== plan.nextRange) {
      throw new Error(
        `${FILES.package} engines.dsh is ${JSON.stringify(remoteRange)}, expected ${JSON.stringify(plan.range)} or ${JSON.stringify(plan.nextRange)}`,
      )
    }
    const changed = rewriteCompat({
      files,
      range: remoteRange,
      nextRange: plan.nextRange,
      candidates: plan.candidates,
    })
    if (changed.size === 0) {
      log('nothing to change')
      return { changed: false }
    }
    const entries = []
    for (const [path, content] of changed) {
      const blob = await githubJson(
        fetchImpl,
        token,
        'POST',
        `/repos/${repository}/git/blobs`,
        { content, encoding: 'utf-8' },
      )
      entries.push({ path, mode: '100644', type: 'blob', sha: blob.sha })
    }
    const tree = await githubJson(
      fetchImpl,
      token,
      'POST',
      `/repos/${repository}/git/trees`,
      { base_tree: headCommit.tree.sha, tree: entries },
    )
    const message = commitMessage(plan)
    const created = await githubJson(
      fetchImpl,
      token,
      'POST',
      `/repos/${repository}/git/commits`,
      { message, tree: tree.sha, parents: [head] },
    )
    const response = await githubRequest(
      fetchImpl,
      token,
      'PATCH',
      `/repos/${repository}/git/refs/heads/${encodeURIComponent(branch)}`,
      { sha: created.sha, force: false },
    )
    if (response.ok) {
      log(`committed ${created.sha} to ${branch}: ${message}`)
      return { changed: true, sha: created.sha }
    }
    const detail = await response.text()
    if (response.status === 422 && attempt < 3) {
      log(`ref moved while committing; retrying (${attempt}/3)`)
      continue
    }
    throw new Error(
      `GitHub updating ${branch} failed with ${response.status}: ${detail}`,
    )
  }
  throw new Error(`could not update ${branch} after 3 attempts`)
}

export async function reportFailure({
  env = process.env,
  fetchImpl = fetch,
  log = console.log,
} = {}) {
  const { token, repository } = githubIdentity(env)
  const plan = loadPlan(env)
  const versions =
    plan.candidates.length > 0 ? plan.candidates.join(', ') : '(unknown)'
  const title = `bridge: dsh ${versions} compatibility check failed`
  const existing = await githubJson(
    fetchImpl,
    token,
    'GET',
    `/repos/${repository}/issues?state=open&per_page=100`,
  )
  if (Array.isArray(existing) && existing.some((issue) => issue.title === title)) {
    log(`issue already open: ${title}`)
    return
  }
  const runUrl =
    env.GITHUB_SERVER_URL && env.GITHUB_REPOSITORY && env.GITHUB_RUN_ID
      ? `${env.GITHUB_SERVER_URL}/${env.GITHUB_REPOSITORY}/actions/runs/${env.GITHUB_RUN_ID}`
      : undefined
  const body = [
    'The bridge compatibility check failed; no compatibility range was committed.',
    runUrl ? `Run: ${runUrl}` : undefined,
    `Current range: \`${plan.range}\``,
    `Candidates: ${plan.candidates.join(', ') || '(none)'}`,
    'See the run log for the failed unit or smoke test.',
  ]
    .filter(Boolean)
    .join('\n\n')
  await githubJson(fetchImpl, token, 'POST', `/repos/${repository}/issues`, {
    title,
    body,
  })
  log(`opened issue: ${title}`)
}

async function main(argv = process.argv.slice(2)) {
  const command = argv[0] ?? 'plan'
  const env = process.env
  switch (command) {
    case 'plan': {
      const range = readCurrentRange()
      const tags = await fetchDistTags()
      const verified = readVerified()
      const requested = String(
        env.DSH_FOLLOW_VERSIONS ?? env.DSH_FOLLOW_VERSION ?? '',
      )
        .split(/[\s,]+/)
        .map((version) => version.trim())
        .filter(Boolean)
      const result = planFor({
        tags,
        range,
        payloadVersions: requested,
        verified,
      })
      savePlan(result, env)
      setOutputs(
        {
          candidates: result.candidates.join(','),
          needs_update: String(result.needsUpdate),
          needs_commit: String(result.needsCommit),
          next_range: result.nextRange,
        },
        env,
      )
      console.log(JSON.stringify(result, null, 2))
      return
    }
    case 'apply': {
      const result = applyLocal(loadPlan(env))
      setOutputs({ changed: String(result.changed) }, env)
      console.log(JSON.stringify(result))
      return
    }
    case 'commit': {
      const result = await commitRange()
      setOutputs({ changed: String(result.changed) }, env)
      return
    }
    case 'report': {
      await reportFailure()
      return
    }
    default:
      throw new Error(`unknown command: ${command}`)
  }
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
