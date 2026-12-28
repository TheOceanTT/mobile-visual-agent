import assert from 'node:assert/strict'
import { createServer } from 'node:http'
import { once } from 'node:events'
import { execFile } from 'node:child_process'
import { promisify } from 'node:util'
import { mkdtemp, mkdir, writeFile, readFile, rm } from 'node:fs/promises'
import { join, dirname } from 'node:path'
import { tmpdir } from 'node:os'
import { randomUUID } from 'node:crypto'
import { PNG } from 'pngjs'
import { helperPath } from '../../src/driver/iphone.mjs'
import { binary } from '../../cli.mjs'

export const run = promisify(execFile)
export const app = 'org.example.rust'

export async function fixture(t) {
  const device = randomUUID()
  const dir = await mkdtemp(join(tmpdir(), 'mobile-rust-'))
  const state = { calls: [], prompts: [], taps: 0, releases: [] }
  const frame = { x: 0.1, y: 0.1, width: 0.5, height: 0.5 }
  const server = createServer(async (req, res) => {
    if (state.token && req.headers.authorization !== 'Bearer ' + state.token) return res.writeHead(401).end()
    if (req.url === '/tools') return res.end(JSON.stringify({ tools: [] }))
    if (req.url === '/preview/simulator-server/' + device) {
      return res.end(JSON.stringify({ udid: state.streamDevice ?? device, streamUrl: state.streamUrl }))
    }
    if (req.url === '/artifacts/screen') {
      const img = new PNG({ width: 48, height: 32 })
      img.data.fill(state.taps ? 230 : 50)
      state.paint?.(img)
      return res.end(PNG.sync.write(img))
    }
    let body = ''
    for await (const chunk of req) body += chunk
    if (req.url === '/vision') {
      const { messages } = JSON.parse(body)
      state.prompts.push(messages)
      if (state.onModel) await state.onModel()
      const content = state.reply ? JSON.stringify(await state.reply(messages)) : state.observe
        ? JSON.stringify(state.observe(messages[1].content))
        : messages.length === 1 ? 'tap' : JSON.stringify({ action: state.taps ? 'done' : 'tap', ref: 1 })
      return res.end(JSON.stringify({ choices: [{ message: { content } }] }))
    }
    const method = req.url.split('/').at(-1)
    state.calls.push(method)
    const session = req.headers['x-argent-session']
    const reject = code => res.writeHead(409).end(JSON.stringify({
      error: 'Private device details must stay out of the report', error_code: code, error_kind: 'validation'
    }))
    if (method === 'release-device') {
      const args = JSON.parse(body)
      state.releases.push({ session, args })
      if (state.releaseError) return reject(state.releaseError)
      const owned = session && session === state.owner && args.udid === device
      if (owned) state.owner = undefined
      return res.end(JSON.stringify({ data: { released: owned ? [device.toUpperCase()] : [] } }))
    }
    if (method !== 'list-devices' && method !== 'e2e-check') {
      if (state.owner && session !== state.owner) return reject('DEVICE_IN_USE')
      state.owner = session
    }
    if (method === 'ui-tree' && state.onTree) return state.onTree()
    if (method === 'describe') state.describeArgs = JSON.parse(body)
    if (method === 'launch-app') state.launchArgs = JSON.parse(body)
    if (['gesture-custom', 'gesture-swipe', 'keyboard'].includes(method)) {
      const args = JSON.parse(body)
      if (method === 'gesture-swipe') state.onSwipe?.(args)
      ;(state.operations ??= []).push([method, args])
      const data = { 'gesture-custom': { events: 2 }, 'gesture-swipe': { swiped: true }, keyboard: { typed: args.text } }
      return res.end(JSON.stringify({ data: data[method] }))
    }
    if (method === 'gesture-tap') {
      state.tapArgs = JSON.parse(body)
      state.taps++
      if (state.onTap) await state.onTap()
    }
    const root = { identifier: 'go', label: state.taps ? '已打开' : '打开', type: 'button', frame, children: [] }
    const data = {
      'list-devices': { devices: state.devices ?? [{ udid: device, kind: 'simulator', platform: 'ios', state: 'Booted' }] },
      'foreground-app': { bundleId: state.foreground ?? app },
      'launch-app': { launched: true, bundleId: app },
      describe: state.description ?? description('  AXButton "' + root.label + '" id="go" (0.1,0.1,0.5,0.5)'),
      'e2e-check': { problems: [] },
      'e2e-execute': { ok: true, steps: [] },
      'ui-tree': { schemaVersion: 1, foregroundApp: app, roots: state.roots ? state.roots().map(n => ({ type: 'button', frame, children: [], ...n })) : [root] },
      screenshot: { image: { __argentArtifact: true, id: 'screen', filename: 'screen.png', mimeType: 'image/png' } },
      'gesture-tap': { tapped: true }
    }
    res.end(JSON.stringify({ data: data[method] }))
  })
  server.listen(0, '127.0.0.1')
  await once(server, 'listening')
  const url = 'http://127.0.0.1:' + server.address().port
  const env = { ...process.env, ARGENT_TOOLS_URL: url, ARGENT_AUTH_TOKEN: '',
    MVA_JSON: '1', VISION_URL: url + '/vision', VISION_MODEL: 'test', VISION_TOKEN: '' }
  for (const key of ['DEVICE', 'APP', 'MVA_STREAM_URL', 'MVA_ALLOW_SCREEN', 'MVA_ALLOW_UI', 'MVA_ALLOW_ACTIONS', 'MVA_EVIDENCE', 'MVA_VIDEO']) delete env[key]
  const files = new Set()
  t.after(async () => {
    server.close()
    await rm(dir, { recursive: true, force: true })
    for (const id of files) await rm(new URL('../../.runs/' + id, import.meta.url), { recursive: true, force: true })
  })
  function track(result) { if (result.id) files.add(result.id); return result }
  async function call(...args) {
    const { stdout } = await run(binary, args, { env, timeout: 15000 })
    return track(JSON.parse(stdout.trim().split('\n').at(-1)))
  }
  const path = join(dir, 'case.json')
  await writeFile(path, JSON.stringify({ version: 1, name: 'watch', app,
    steps: [{ tap: { id: 'go' }, watch: true, expect: [{ label: '已打开' }] }] }))
  return { device, state, call, track, env, path }
}

export function description(...lines) {
  return { source: 'xcuitest-runner', bundleId: app, description: [
    'Source: xcuitest-runner | Mode: nested | Frame: (x,y,w,h) [0,1]',
    'ROOT Application (0,0,1,1)', ...lines
  ].join('\n') }
}

export async function iphone(t) {
  const f = await fixture(t)
  f.state.devices = [{ platform: 'ios', kind: 'device', state: 'connected', transportType: 'wired',
    udid: f.device, model: 'iPhone 16', name: 'Test’s iPhone' }]
  f.env.ARGENT_HOME_DIR = dirname(f.path)
  return f
}

export async function askExit(f, code, ...args) {
  return f.call(...args).then(() => assert.fail('意外成功'), err => {
    assert.equal(err.code, code, err.stderr || err.stdout)
    return f.track(JSON.parse(err.stdout))
  })
}

// 用独立子进程模拟 USB 工具的事件协议。FFmpeg、Rust 采样和 SDK 均走实际链路。
export async function captureHelper(f, event) {
  const path = await helperPath(f.env.ARGENT_HOME_DIR)
  await mkdir(dirname(path), { recursive: true })
  await rm(path + '.closed', { force: true })
  await writeFile(path, `#!/usr/bin/env node
const fs = require('node:fs')
if (process.argv[2] !== '--name' || process.argv[3] !== 'Test’s iPhone') process.exit(2)
function exit() { fs.writeFileSync(__filename + '.closed', 'closed'); process.exit(0) }
process.on('SIGTERM', exit)
process.stdin.on('end', exit).resume()
console.log(JSON.stringify({event: 'awaiting_permission'}))
console.log(JSON.stringify(${JSON.stringify(event)}))
`, { mode: 0o700 })
  return async () => assert.equal(await readFile(path + '.closed', 'utf8'), 'closed')
}
