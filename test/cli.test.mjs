import test from 'node:test'
import assert from 'node:assert/strict'
import { createServer } from 'node:http'
import { once } from 'node:events'
import { execFile, spawn } from 'node:child_process'
import { promisify } from 'node:util'
import { mkdtemp, writeFile, readFile, rm } from 'node:fs/promises'
import { join, dirname } from 'node:path'
import { tmpdir } from 'node:os'
import { randomUUID } from 'node:crypto'
import { createInterface } from 'node:readline'
import { setTimeout as wait } from 'node:timers/promises'
import { PNG } from 'pngjs'
import { binary } from '../cli.mjs'

const run = promisify(execFile)
const app = 'org.example.rust'

async function fixture(t) {
  const device = randomUUID()
  const dir = await mkdtemp(join(tmpdir(), 'mobile-rust-'))
  const state = { calls: [], prompts: [], taps: 0 }
  const frame = { x: 0.1, y: 0.1, width: 0.5, height: 0.5 }
  const server = createServer(async (req, res) => {
    if (req.url === '/tools') return res.end(JSON.stringify({ tools: [] }))
    if (req.url === '/artifacts/screen') {
      const img = new PNG({ width: 48, height: 32 })
      img.data.fill(state.taps ? 230 : 50)
      return res.end(PNG.sync.write(img))
    }
    let body = ''
    for await (const chunk of req) body += chunk
    if (req.url === '/vision') {
      const { messages } = JSON.parse(body)
      state.prompts.push(messages)
      const content = messages.length === 1 ? 'tap' : JSON.stringify({ action: state.taps ? 'done' : 'tap', ref: 1 })
      return res.end(JSON.stringify({ choices: [{ message: { content } }] }))
    }
    const method = req.url.split('/').at(-1)
    state.calls.push(method)
    if (method === 'gesture-tap') state.taps++
    const root = { identifier: 'go', label: state.taps ? '已打开' : '打开', type: 'button', frame, children: [] }
    const data = {
      'list-devices': { devices: [{ udid: device, kind: 'simulator', platform: 'ios' }] },
      'ui-tree': { schemaVersion: 1, foregroundApp: app, roots: [root] },
      screenshot: { image: { __argentArtifact: true, id: 'screen', filename: 'screen.png', mimeType: 'image/png' } },
      'gesture-tap': { tapped: true }
    }
    res.end(JSON.stringify({ data: data[method] }))
  })
  server.listen(0, '127.0.0.1')
  await once(server, 'listening')
  const url = 'http://127.0.0.1:' + server.address().port
  const env = { ...process.env, ARGENT_TOOLS_URL: url, ARGENT_AUTH_TOKEN: '',
    VISION_URL: url + '/vision', VISION_MODEL: 'test', VISION_TOKEN: '' }
  const files = new Set()
  t.after(async () => {
    server.close()
    await rm(dir, { recursive: true, force: true })
    for (const id of files) await rm(new URL('../.runs/' + id, import.meta.url), { recursive: true, force: true })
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

test('Rust CLI 使用真实 SDK 回环和模型接口，未授权时只发送控件', async t => {
  const { call, device, state } = await fixture(t)
  const result = await call('run', '--device', device, '--app', app, '--task', '打开页面',
    '--planner', 'model', '--allow-ui', '--expect', '已打开')
  assert.equal(result.status, 'pass')
  assert.equal(state.taps, 1)
  assert.deepEqual(state.prompts.map(m => m[1].content.length), [1, 1])
  assert.equal(JSON.parse(state.prompts[1][1].content[0].text).history[0].label, '打开')
})

test('Rust CLI 视觉审批、采样报告和证据来自同一次动作', async t => {
  const { call, device, path, state } = await fixture(t)
  const result = await call('run', '--device', device, '--case', path, '--mode', 'agent', '--allow-crops', '--evidence')
  const report = JSON.parse(await readFile(result.file))
  assert.equal(state.taps, 1)
  assert.equal(report.released, true)
  assert.equal(report.steps[0].process.status, 'pass')
  const image = state.prompts[0][0].content[1].image_url.url.split(',')[1]
  assert.equal(PNG.sync.read(Buffer.from(image, 'base64')).width, 25)
  assert.equal(PNG.sync.read(await readFile(join(dirname(result.file), '1-after.png'))).width, 25)
})

test('Rust CLI 宿主回复必须对应本轮，不接受上一轮编号', async t => {
  const { env, device, track, state } = await fixture(t)
  const child = spawn(binary, ['run', '--device', device, '--app', app, '--task', '打开页面',
    '--planner', 'host', '--allow-ui'], { env, timeout: 10000 })
  const exited = once(child, 'close')
  const replies = []
  for await (const line of createInterface({ input: child.stdout })) {
    const msg = track(JSON.parse(line))
    replies.push(msg)
    if (msg.turn) child.stdin.end('{"turn":0,"action":"tap","ref":1}\n')
  }
  assert.equal((await exited)[0], 3)
  assert.equal(replies[0].turn, 1)
  assert.equal(replies[1].reason, 'wrong_turn')
  assert.equal(state.taps, 0)
})

test('后台任务持有设备锁，停止后释放锁且不会重发点击', async t => {
  const { call, device, path, state, track } = await fixture(t)
  const { id } = await call('submit', '--device', device, '--case', path)
  let progress
  for (let i = 0; i < 100; i++) {
    progress = await call('status', id)
    if (progress.steps[0]?.live?.length) break
    await wait(30)
  }
  assert.equal(progress.status, 'running')
  assert.ok(progress.steps[0].live.length > 0)
  assert.equal(state.taps, 1)
  await assert.rejects(call('run', '--device', device, '--mode', 'probe'), e =>
    track(JSON.parse(e.stdout)).reason === 'device_busy')
  await call('stop', id)
  let report
  for (let i = 0; i < 100; i++) {
    report = await call('status', id)
    if (report.finished) break
    await wait(30)
  }
  assert.equal(report.status, 'stopped')
  assert.equal(report.released, true)
  assert.equal(state.taps, 1)
})
