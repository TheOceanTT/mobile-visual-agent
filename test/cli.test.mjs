import test from 'node:test'
import assert from 'node:assert/strict'
import { createServer } from 'node:http'
import { createServer as createTcpServer } from 'node:net'
import { once } from 'node:events'
import { execFile, spawn } from 'node:child_process'
import { promisify } from 'node:util'
import { mkdir, mkdtemp, writeFile, readFile, rm } from 'node:fs/promises'
import { join, dirname } from 'node:path'
import { tmpdir } from 'node:os'
import { randomUUID } from 'node:crypto'
import { createInterface } from 'node:readline'
import { setTimeout as wait } from 'node:timers/promises'
import { PNG } from 'pngjs'
import { binary } from '../cli.mjs'
import { helperPath, phoneTree } from '../src/iphone.mjs'

const run = promisify(execFile)
const app = 'org.example.rust'

async function fixture(t) {
  const device = randomUUID()
  const dir = await mkdtemp(join(tmpdir(), 'mobile-rust-'))
  const state = { calls: [], prompts: [], taps: 0, releases: [] }
  const frame = { x: 0.1, y: 0.1, width: 0.5, height: 0.5 }
  const server = createServer(async (req, res) => {
    if (req.url === '/tools') return res.end(JSON.stringify({ tools: [] }))
    if (req.url === '/preview/simulator-server/' + device) {
      return res.end(JSON.stringify({ udid: state.streamDevice ?? device, streamUrl: state.streamUrl }))
    }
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
    if (method === 'gesture-tap') {
      state.tapArgs = JSON.parse(body)
      state.taps++
      if (state.onTap) await state.onTap()
    }
    const root = { identifier: 'go', label: state.taps ? '已打开' : '打开', type: 'button', frame, children: [] }
    const data = {
      'list-devices': { devices: state.devices ?? [{ udid: device, kind: 'simulator', platform: 'ios', state: 'Booted' }] },
      'foreground-app': { bundleId: app },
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

test('inspect 后立即 run，各自用原会话释放同一台设备', async t => {
  const { call, device, state } = await fixture(t)
  const inspect = await call('run', '--device', device, '--app', app, '--mode', 'inspect')
  const task = await call('run', '--device', device, '--app', app, '--task', '点击打开', '--expect', '已打开')
  assert.notEqual(inspect.id, task.id)
  assert.equal(state.taps, 1)
  assert.equal(state.owner, undefined)
  assert.deepEqual(state.releases, [inspect, task].map(({ id }) => ({ session: id, args: { udid: device } })))
  for (const result of [inspect, task]) {
    const report = JSON.parse(await readFile(result.file))
    assert.equal(report.argentRelease, 'released')
    assert.equal(report.localLockReleased, true)
    assert.equal(report.released, true)
  }
})

test('Android 自然语言任务按文字打开列表项，再点击 TextView 操作', async t => {
  const { call, device, state } = await fixture(t)
  state.devices = [{ platform: 'android', kind: 'device', state: 'device', serial: device }]
  const text = { type: 'android.widget.TextView', role: 'StaticText' }
  const taps = []
  state.onTap = () => taps.push(state.tapArgs)
  state.roots = () => [
    [{ ...text, identifier: app + ':id/tvTitle', label: '示例值班号-beta' }],
    [{ ...text, identifier: app + ':id/action', label: '查看原文',
      frame: { x: 0.5, y: 0.5, width: 0.25, height: 0.25 } }],
    [{ ...text, label: '原文详情', heading: true }]
  ][state.taps]
  await call('run', '--app', app, '--task', '打开示例值班号-beta，点击查看原文', '--expect', '原文详情')
  assert.deepEqual(taps, [{ udid: device, x: 0.35, y: 0.35 }, { udid: device, x: 0.625, y: 0.625 }])
})

test('回放结束后释放 e2e-execute 占用的设备', async t => {
  const f = await fixture(t)
  const result = await f.call('run', '--device', f.device, '--mode', 'replay', '--file', f.path)
  assert.deepEqual(f.state.calls, ['list-devices', 'e2e-check', 'e2e-execute', 'release-device'])
  assert.deepEqual(f.state.releases, [{ session: result.id, args: { udid: f.device } }])
  assert.equal(f.state.owner, undefined)
})

test('读取控件时终端 Ctrl+C，桥接进程仍用原会话释放设备', { skip: process.platform === 'win32' }, async t => {
  const f = await fixture(t)
  const child = spawn(binary, ['run', '--device', f.device, '--mode', 'inspect', '--app', app],
    { env: f.env, detached: true, timeout: 10000 })
  const exited = once(child, 'close')
  // 向整个前台进程组发信号，模拟终端中断时仍有请求未返回。
  f.state.onTree = () => process.kill(-child.pid, 'SIGINT')
  let stdout = ''
  for await (const chunk of child.stdout) stdout += chunk
  assert.equal((await exited)[0], 4)
  const result = f.track(JSON.parse(stdout))
  assert.equal(result.reason, 'stop_requested')
  assert.deepEqual(f.state.releases, [{ session: result.id, args: { udid: f.device } }])
  assert.equal(f.state.owner, undefined)
})

test('保留 Argent DEVICE_IN_USE 错误码和其他会话持有的设备锁', async t => {
  const f = await fixture(t)
  const owner = f.state.owner = randomUUID()
  const result = await askExit(f, 3, 'run', '--device', f.device, '--app', app, '--mode', 'inspect')
  assert.equal(result.reason, 'DEVICE_IN_USE')
  const report = JSON.parse(await readFile(result.file))
  assert.equal(report.reason, 'DEVICE_IN_USE')
  assert.equal(report.argentRelease, 'not_held')
  assert.ok(!JSON.stringify(report).includes('Private device'))
  assert.equal(f.state.owner, owner)
})

test('释放失败单独记录，保留原任务错误并清除本地锁', async t => {
  const f = await fixture(t)
  f.state.releaseError = 'RELEASE_FAILED'
  const run = () => askExit(f, 3, 'run', '--device', f.device, '--app', app, '--task', '确认打开')
  const first = await run()
  assert.equal(first.reason, 'RELEASE_FAILED')
  const report = JSON.parse(await readFile(first.file))
  assert.equal(report.localLockReleased, true)
  assert.equal(report.argentRelease, 'failed')
  assert.equal(report.released, false)
  const next = await run()
  assert.equal(next.reason, 'DEVICE_IN_USE')
  assert.equal(next.cleanupError, 'RELEASE_FAILED')
})

function description(...lines) {
  return { source: 'xcuitest-runner', bundleId: app, description: [
    'Source: xcuitest-runner | Mode: nested | Frame: (x,y,w,h) [0,1]',
    'ROOT Application (0,0,1,1)', ...lines
  ].join('\n') }
}

async function iphone(t) {
  const f = await fixture(t)
  f.state.devices = [{ platform: 'ios', kind: 'device', state: 'connected', transportType: 'wired',
    udid: f.device, model: 'iPhone 16', name: 'Test’s iPhone' }]
  f.env.ARGENT_HOME_DIR = dirname(f.path)
  return f
}

test('自动发现跳过不可用的真机，普通命令和环境变量都能选定设备', async t => {
  const f = await iphone(t)
  const [phone] = f.state.devices
  for (const patch of [{ transportType: 'localNetwork' }, { state: 'paired' }, { model: 'iPad Pro' },
    { claim: 'another session' }, { developerModeEnabled: false }]) {
    f.state.devices.push({ ...phone, udid: randomUUID(), ...patch })
  }
  await f.call('run', '--mode', 'inspect', '--app', app)
  assert.equal(f.state.launchArgs.udid, f.device)
  assert.equal(f.state.calls.filter(m => m === 'list-devices').length, 2)
  const sim = { platform: 'ios', kind: 'simulator', state: 'Booted', udid: randomUUID() }
  f.state.devices.push(sim)
  f.env.DEVICE = sim.udid
  const probe = await f.call('run', '--mode', 'probe')
  assert.equal(JSON.parse(await readFile(probe.file)).capabilities.kind, 'simulator')
  const explicit = await f.call('run', '--mode', 'probe', '--device', f.device)
  assert.equal(JSON.parse(await readFile(explicit.file)).capabilities.kind, 'device')
  assert.equal(f.state.calls.filter(m => m === 'list-devices').length, 4)
})

test('自然语言指定 iPhone 真机或模拟器时只选匹配类型，无匹配时不改选', async t => {
  const f = await iphone(t)
  const [phone] = f.state.devices
  const sim = { platform: 'ios', kind: 'simulator', state: 'Booted', udid: randomUUID() }
  f.state.devices.unshift(sim, { platform: 'android', kind: 'device', state: 'device', serial: 'android' })
  let platform
  f.state.reply = messages => {
    if (messages[0].content.includes('将用户的一句话分流')) return { kind: 'task', platform }
    const { history } = JSON.parse(messages[1].content[0].text)
    return { action: history.length ? 'done' : 'read', ref: 1 }
  }
  const args = ['--app', app, '--allow-ui', '--allow-actions']
  platform = 'iphone'
  const out = await f.call('ask', '在 iPhone 真机查看首页', ...args)
  assert.equal(f.state.launchArgs.udid, phone.udid)
  assert.equal(JSON.parse(await readFile(out.file)).capabilities.kind, 'device')
  assert.ok(!JSON.stringify(f.state.prompts).includes(phone.udid))
  platform = 'ios-simulator'
  const simulator = await f.call('ask', '在 iOS 模拟器查看首页', ...args)
  assert.equal(JSON.parse(await readFile(simulator.file)).capabilities.kind, 'simulator')
  platform = 'iphone'
  phone.claim = 'another session'
  assert.equal((await askExit(f, 3, 'ask', '在 iPhone 真机查看首页', ...args)).reason, 'DEVICE_IN_USE')
  f.state.devices.pop()
  assert.equal((await askExit(f, 3, 'ask', '在 iPhone 真机查看首页', ...args)).reason, 'device_unavailable')
  assert.equal(f.state.taps, 0)
})

test('多台 iPhone 非交互不代选，后台和面板无指定设备时不发现', async t => {
  const f = await iphone(t)
  f.state.devices.push({ ...f.state.devices[0], name: 'Second phone', udid: randomUUID() })
  assert.equal((await askExit(f, 3, 'run', '--mode', 'probe')).reason, 'ambiguous_device')
  assert.equal((await askExit(f, 3, 'submit', '--case', f.path)).reason, 'device_required')
  assert.equal((await askExit(f, 3, 'run', '--mode', 'probe', '--panel', '/unused')).reason, 'device_required')
  assert.deepEqual(f.state.calls, ['list-devices'])
})

test('真机原始快照解析保留可见状态，排除输入子树、越界控件和不完整快照', () => {
  const data = description(
    '  Window (0,0,1,1)',
    '    AXTextField "密码" (0,0,1,0.1)',
    '      AXStaticText "hidden" (0,0,0.2,0.1)',
    '    AXButton "打开" value="1" id="open" [selected,disabled] (0.1,0.2,0.3,0.4)',
    '    AXStaticText "系统版本" value="26.5" (0,0.5,1,0.2)',
    '    AXButton "离屏" (0,1,1,0)')
  const { nodes } = phoneTree(data)
  assert.deepEqual(nodes.map(n => n.label), [undefined, '打开', '系统版本'])
  assert.equal(nodes[1].identifier, 'open')
  assert.equal(nodes[1].disabled, true)
  assert.equal(nodes[1].selected, true)
  assert.equal(nodes[2].value, '26.5')
  assert.throws(() => phoneTree({ ...data, hint: 'truncated' }), /incomplete_ios_snapshot/)
  assert.throws(() => phoneTree(description('  Alert (0,0,1,1)')), /alert_present/)
  assert.throws(() => phoneTree(description('  AXButton "错误" @(0,0)')), /invalid_ios_description/)
  assert.throws(() => phoneTree(description('  AXButton "错误" (0,0,2,1)')), /invalid_bounds/)
})

test('iPhone 探测、inspect 和自然语言导航共用真机 Runner 协议', async t => {
  const f = await iphone(t)
  const probe = await f.call('run', '--device', f.device, '--mode', 'probe')
  const info = JSON.parse(await readFile(probe.file))
  assert.equal(info.capabilities.automation, true)
  assert.equal(info.capabilities.live, true)
  assert.equal(info.argentRelease, 'not_used')
  await f.call('run', '--device', f.device, '--app', app, '--mode', 'inspect')
  assert.deepEqual(f.state.calls, ['list-devices', 'list-devices', 'launch-app', 'describe', 'release-device'])
  assert.deepEqual(f.state.launchArgs, { udid: f.device, bundleId: app })
  assert.deepEqual(f.state.describeArgs, { udid: f.device, raw: true })
  f.state.reply = () => f.state.prompts.length === 1 ? { kind: 'task', platform: 'ios' }
    : { action: f.state.taps ? 'done' : 'tap', ref: 1 }
  const result = await f.call('ask', '打开详情', '--device', f.device, '--app', app, '--allow-actions', '--allow-ui')
  assert.equal(result.status, 'pass')
  assert.deepEqual(f.state.tapArgs, { udid: f.device, x: 0.35, y: 0.35 })
  assert.equal(f.state.taps, 1)
  assert.equal(f.state.calls.includes('foreground-app'), false)
  assert.equal(f.state.calls.includes('ui-tree'), false)
  assert.equal(f.state.owner, undefined)
})

test('iPhone 测试集复用已绑定应用，检查页面后回收会话', async t => {
  const f = await iphone(t)
  const file = f.path + '.csv'
  await writeFile(file, 'id,task,expect\nA,确认打开,打开\nB,确认打开,打开\n')
  const out = await f.call('test', file, '--app', app)
  const report = JSON.parse(await readFile(out.file))
  assert.deepEqual(report.cases.map(row => row.status), ['pass', 'pass'])
  assert.equal(f.state.calls.filter(c => c === 'launch-app').length, 1)
  assert.equal(report.argentRelease, 'released')
  assert.equal(f.state.taps, 0)
})

test('真机未连 USB、关闭开发者模式、应用变化时均不点击', async t => {
  const f = await iphone(t)
  const task = () => askExit(f, 3, 'run', '--device', f.device, '--app', app, '--task', '点击打开')
  const phone = f.state.devices[0]
  phone.transportType = 'localNetwork'
  assert.equal((await task()).reason, 'ios_usb_required')
  phone.transportType = 'wired'
  phone.developerModeEnabled = false
  assert.equal((await task()).reason, 'ios_developer_mode_required')
  phone.developerModeEnabled = true
  f.state.description = { ...description('  AXButton "打开" (0,0,1,1)'), bundleId: 'org.example.other' }
  assert.equal((await task()).reason, 'wrong_foreground')
  assert.equal(f.state.taps, 0)
  assert.equal(f.state.owner, undefined)
})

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
  assert.equal(report.argentRelease, 'released')
  assert.deepEqual(state.releases, [{ session: id, args: { udid: device } }])
  assert.equal(report.released, true)
  assert.equal(state.taps, 1)
})

// 通过真实的 TCP / HTTP 连接送入编码帧，覆盖 FFmpeg 和 Rust 之间的管道。
async function feed(t, codec, sample) {
  const raw = codec === 'h264'
  async function encode(color) {
    const { stdout } = await run('ffmpeg', ['-v', 'error', '-f', 'lavfi', '-i', 'color=c=' + color + ':size=64x48',
      '-frames:v', '1', '-threads', '1', ...(raw
        ? ['-c:v', 'libx264', '-tune', 'zerolatency', '-g', '1', '-f', 'h264']
        : ['-c:v', 'mjpeg', '-f', 'image2pipe']), 'pipe:1'], { encoding: 'buffer' })
    return raw ? stdout : Buffer.concat([Buffer.from('--BoundaryString\r\nContent-type: image/jpeg\r\nContent-Length: ' +
      stdout.length + '\r\n\r\n'), stdout, Buffer.from('\r\n')])
  }
  const frames = await Promise.all(['black', 'white'].map(encode))
  let connections = 0
  function send(out) {
    connections++
    out.on('error', err => { if (err.code !== 'ECONNRESET' && err.code !== 'EPIPE') throw err })
    const timer = setInterval(() => {
      const i = sample()
      if (i === null) {
        clearInterval(timer)
        out.end()
      } else if (i !== undefined) out.write(frames[i])
    }, 55)
    out.once('close', () => clearInterval(timer))
  }
  const server = raw ? createTcpServer(send) : createServer((req, res) => {
    res.writeHead(200, { 'Content-Type': 'multipart/x-mixed-replace; boundary=--BoundaryString' })
    send(res)
  })
  server.listen(0, '127.0.0.1')
  await once(server, 'listening')
  t.after(() => {
    server.close()
    assert.equal(connections, 1)
  })
  return (raw ? 'tcp' : 'http') + '://127.0.0.1:' + server.address().port
}

const hasDecoder = await run('ffmpeg', ['-version']).then(() => true, () => false)
const streaming = { skip: !hasDecoder && '需要 FFmpeg' }

// 用独立子进程模拟 USB 工具的事件协议。FFmpeg、Rust 采样和 SDK 均走实际链路。
async function captureHelper(f, event) {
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

test('iPhone 只读观察自动连接采集工具，不启动应用、不调用截图，生成 HTML 后关闭采集', streaming, async t => {
  const f = await iphone(t)
  let frames = 0
  const url = await feed(t, 'mpjpeg', () => Number(++frames > 12))
  const closed = await captureHelper(f, { event: 'ready', device: "Test's iPhone", port: Number(new URL(url).port) })
  f.state.devices[0].developerModeEnabled = false
  f.env.MVA_ALLOW_SCREEN = '1'
  f.state.reply = messages => f.state.prompts.length === 1 ? watchPlan
    : f.state.prompts.length === 2 ? located : observeReply(messages[1].content, 'normal')
  const out = await f.call(streamingGoal)
  const report = JSON.parse(await readFile(out.file))
  assert.equal(report.stream.source, 'mpjpeg')
  assert.ok(report.stream.frames > 12)
  assert.equal(report.summary.changedFrames, 1)
  assert.ok((await readFile(out.html, 'utf8')).includes('mpjpeg'))
  assert.deepEqual(f.state.calls, ['list-devices', 'list-devices'])
  await closed()
})

test('iPhone 自然语言先导航再观察，同一连接完成定位、点击、复核和监测', streaming, async t => {
  const f = await iphone(t)
  let ticks = 0
  const url = await feed(t, 'mpjpeg', () => f.state.ready ? Number(++ticks < 8) : Number(f.state.taps > 0))
  const closed = await captureHelper(f, { event: 'ready', device: "Test's iPhone", port: Number(new URL(url).port) })
  const replies = [watchPlan, { state: 'navigate', target: '示例助手' },
    { action: 'tap', ref: 1 }, { action: 'done', ref: 1 }, located]
  f.state.reply = messages => {
    if (!replies.length) return observeReply(messages[1].content, 'normal')
    const reply = replies.shift()
    if (reply === located) f.state.ready = true
    return reply
  }
  const out = await f.call('ask', streamingGoal, '--device', f.device, '--app', app,
    '--allow-ui', '--allow-actions', '--allow-screen')
  const report = JSON.parse(await readFile(out.file))
  assert.equal(report.status, 'pass')
  assert.equal(report.argentRelease, 'released')
  assert.equal(f.state.taps, 1)
  assert.equal(f.state.calls.filter(c => c === 'launch-app').length, 1)
  assert.ok(!f.state.calls.includes('screenshot'))
  assert.equal(report.summary.changedFrames, 1)
  await closed()
})

test('iPhone 固定用例 --live 用同一视频源复核并采集点击后的画面', streaming, async t => {
  const f = await iphone(t)
  const url = await feed(t, 'mpjpeg', () => Number(f.state.taps > 0))
  const closed = await captureHelper(f, { event: 'ready', device: "Test's iPhone", port: Number(new URL(url).port) })
  const out = await f.call('run', '--device', f.device, '--case', f.path, '--live')
  const report = JSON.parse(await readFile(out.file))
  assert.equal(report.steps[0].source, 'video-stream')
  assert.equal(report.steps[0].process.status, 'pass')
  assert.equal(report.argentRelease, 'released')
  assert.equal(f.state.taps, 1)
  assert.equal(f.state.calls.includes('screenshot'), false)
  await closed()
})

test('iPhone 静止时仅有首帧，完整观察、不补帧、不判定流畅', streaming, async t => {
  const f = await iphone(t)
  let ticks = 0
  const url = await feed(t, 'mpjpeg', () => ++ticks === 1 ? 0 : undefined)
  const closed = await captureHelper(f, { event: 'ready', device: "Test's iPhone", port: Number(new URL(url).port) })
  f.state.reply = async () => {
    if (f.state.prompts.length === 1) return watchPlan
    await wait(1150)
    return located
  }
  const start = Date.now()
  const out = await askExit(f, 2, 'ask', streamingGoal, '--device', f.device, '--allow-screen')
  assert.ok(Date.now() - start >= 3150)
  assert.equal(out.reason, 'no_observed_activity')
  const report = JSON.parse(await readFile(out.file))
  assert.equal(report.stream.onChange, true)
  assert.equal(report.stream.frames, 1)
  assert.equal(report.summary.frames, 1)
  assert.equal(f.state.prompts.length, 2)
  await closed()
})

test('iPhone 采集中断立刻关闭工具，连接丢失不能当作静止', streaming, async t => {
  const f = await iphone(t)
  let ticks = 0
  const url = await feed(t, 'mpjpeg', () => ++ticks < 6 ? 0 : null)
  const closed = await captureHelper(f, { event: 'ready', device: "Test's iPhone", port: Number(new URL(url).port) })
  const out = await observeResult(f, 3, '--live', '--allow-screen')
  assert.equal(out.reason, 'stream_disconnected')
  await closed()
})

test('iPhone 收到停止请求后关闭 USB 采集进程', streaming, async t => {
  const f = await iphone(t)
  const url = await feed(t, 'mpjpeg', () => 0)
  const closed = await captureHelper(f, { event: 'ready', device: "Test's iPhone", port: Number(new URL(url).port) })
  const child = spawn(binary, ['observe', '--task', '观察列表', '--live', '--device', f.device, '--allow-screen'],
    { env: f.env, timeout: 10000 })
  const exited = once(child, 'close')
  const output = []
  child.stdout.on('data', chunk => output.push(chunk))
  for await (const line of createInterface({ input: child.stderr })) {
    if (line.startsWith('Observing ')) {
      child.kill('SIGTERM')
      break
    }
  }
  assert.equal((await exited)[0], 4)
  const result = f.track(JSON.parse(Buffer.concat(output)))
  assert.equal(result.reason, 'stop_requested')
  await closed()
})

test('iPhone 同名或采集设备不符时不读帧，完整传递相机权限错误', async t => {
  const f = await iphone(t)
  const observe = () => observeResult(f, 3, '--device', f.device, '--live', '--allow-screen')
  f.state.devices.push({ ...f.state.devices[0], udid: randomUUID() })
  assert.equal((await observe()).reason, 'ambiguous_ios_screen')
  f.state.devices.pop()
  let closed = await captureHelper(f, { event: 'ready', port: 9100, device: 'Other' })
  assert.equal((await observe()).reason, 'wrong_stream_device')
  await closed()
  closed = await captureHelper(f, { event: 'error', code: 'camera_permission_denied' })
  assert.equal((await observe()).reason, 'ios_camera_permission_denied')
  assert.equal(f.state.prompts.length, 0)
  await closed()
})

test('H.264 流在点击回执等待期间持续采集，保留关键帧和局部证据', streaming, async t => {
  const { call, state, device, path } = await fixture(t)
  state.onTap = () => wait(900)
  const url = await feed(t, 'h264', () => Number(state.taps > 0))
  const result = await call('run', '--device', device, '--case', path, '--stream-url', url, '--evidence')
  const { stream, steps: [step] } = JSON.parse(await readFile(result.file))
  assert.equal(state.calls.includes('screenshot'), false)
  assert.equal(state.taps, 1)
  assert.equal(step.source, 'video-stream')
  assert.equal(step.receipt, 'acknowledged')
  assert.equal(step.process.status, 'pass')
  assert.equal(stream.source, 'h264')
  assert.equal(stream.keyframes, 2)
  assert.equal(stream.buffered, 8)
  assert.ok(step.live.length > 30)
  const transition = step.live.find(f => f.keyframe)
  assert.equal(transition.sourceSeq, stream.latestKeyframe)
  assert.ok(transition.sourceSeq < step.ackSourceSeq)
  assert.equal(stream.recentKeyframes.length, 2)
  const crop = PNG.sync.read(await readFile(join(dirname(result.file), transition.evidence)))
  assert.ok(crop.data[0] > 220 && crop.width < 64)
  assert.ok(step.live.every((f, i) => f.sourceSeq === step.live[0].sourceSeq + i))
  t.diagnostic(JSON.stringify({ stream, samples: step.live.length, transition }))
})

for (const fault of ['stale_target', 'stream_disconnected', 'stream_stalled']) {
  test('MJPEG 推理中遇到 ' + fault + ' 时不点击、不改用截图', streaming, async t => {
    const { call, state, device, track } = await fixture(t)
    let tick = 0
    state.onModel = () => wait(fault === 'stale_target' ? 1000 : 1800)
    const url = await feed(t, 'mpjpeg', () => {
      if (!state.prompts.length) return 0
      if (fault === 'stream_disconnected') return null
      if (fault === 'stream_stalled') return undefined
      return Number(++tick === 2)
    })
    const result = await call('run', '--device', device, '--app', app, '--task', '打开页面',
      '--planner', 'model', '--allow-ui', '--stream-url', url).then(() => assert.fail('意外成功'),
      err => track(JSON.parse(err.stdout)))
    const report = JSON.parse(await readFile(result.file))
    assert.equal(result.reason, fault)
    assert.equal(report.released, true)
    assert.equal(state.calls.includes('screenshot'), false)
    assert.equal(state.prompts.length, 1)
    assert.equal(state.taps, 0)
    if (fault === 'stale_target') {
      assert.equal(report.stream.keyframes, 3)
      assert.ok(report.steps[0].monitored > report.stream.capacity)
    }
  })
}

test('MJPEG 捕捉点击回执前的一帧回退，最终控件正确仍失败', streaming, async t => {
  const { call, state, device, path, track } = await fixture(t)
  let index = 0
  state.onTap = () => wait(900)
  state.onModel = () => wait(400)
  state.streamUrl = await feed(t, 'mpjpeg', () => state.taps ? Number(++index !== 6) : 0)
  const result = await call('run', '--device', device, '--case', path, '--mode', 'agent',
    '--allow-crops', '--live').then(() => assert.fail('漏检回退'), err => track(JSON.parse(err.stdout)))
  const { steps: [step], stream } = JSON.parse(await readFile(result.file))
  assert.equal(result.status, 'fail')
  assert.equal(step.process.reason, 'visual_reverted')
  assert.equal(step.receipt, 'acknowledged')
  assert.equal(stream.keyframes, 4)
  assert.ok(stream.latestKeyframe < step.ackSourceSeq)
  assert.ok(step.monitored > 0)
  assert.equal(state.calls.includes('screenshot'), false)
  assert.equal(state.taps, 1)
  assert.equal(state.prompts.length, 1)
  const crop = state.prompts[0][0].content[1].image_url.url.split(',')[1]
  assert.equal(PNG.sync.read(Buffer.from(crop, 'base64')).width, 33)
  t.diagnostic(JSON.stringify({ stream, monitored: step.monitored, verdict: step.process.reason }))
})

test('Argent 预览设备不匹配时不连接视频、不操作设备', async t => {
  const { call, state, device, path, track } = await fixture(t)
  state.streamDevice = randomUUID()
  const reply = await call('run', '--device', device, '--case', path, '--live')
    .then(() => assert.fail('设备不匹配'), err => track(JSON.parse(err.stdout)))
  assert.equal(reply.reason, 'wrong_stream_device')
  assert.deepEqual(state.calls, ['list-devices'])
})

async function nonzero(f, code, ...args) {
  return f.call('test', ...args).then(() => assert.fail('意外成功'), err => {
    assert.equal(err.code, code, err.stderr || err.stdout)
    return f.track(JSON.parse(err.stdout))
  })
}

test('三份模板都能离线导入，整表校验在连接设备之前完成', async t => {
  const f = await fixture(t)
  for (const type of ['xlsx', 'csv', 'md']) {
    assert.deepEqual(await f.call('test', 'examples/suite.' + type, '--check'), { valid: true, cases: 3 })
  }
  const file = f.path + '.csv'
  for (const [row, expected] of [
    ['A,打开详情,详情,无', 'duplicate_id_case_2'],
    ['B,随意操作,详情,无', 'invalid_task_case_2'],
    ['B,点击详情,详情,未知', 'unknown_visual_case_2']
  ]) {
    await writeFile(file, '\uFEFFid,task,expect,visual\nA,"点击打开,确认详情",详情,无\n' + row)
    const result = await nonzero(f, 3, file, '--device', f.device, '--app', app)
    assert.equal(result.reason, expected)
  }
  assert.deepEqual(f.state.calls, [])
})

test('Excel 模板共用设备，视觉检查后自动返回，显式恢复两次再执行末行', async t => {
  const { call, state, device } = await fixture(t)
  const home = [{ identifier: 'general', label: '通用' }]
  const back = { identifier: 'BackButton', label: '返回' }
  const general = [back, { identifier: 'About', label: '关于本机' }]
  const about = [back, { identifier: 'version', label: 'iOS版本：26.5', type: 'text' }]
  state.roots = () => [home, general, home, general, about, general, home][state.taps]
  const out = await call('test', 'examples/suite.xlsx', '--device', device, '--app', app)
  assert.equal(out.summary.pass, 3)
  assert.equal(state.taps, 6)
  assert.equal(state.calls.filter(m => m === 'list-devices').length, 1)
  const data = JSON.parse(await readFile(out.file))
  assert.equal(data.cases[0].steps[0].process.status, 'pass')
  assert.ok(data.cases.every(row => row.recovery.status === 'pass'))
  assert.equal(data.released, true)
  assert.ok(!(await readFile(out.html, 'utf8')).includes('26.5'))
})

test('CSV 断言失败后恢复，继续执行下一行，报告转义文本', async t => {
  const f = await fixture(t)
  f.state.roots = () => f.state.taps % 2 ? [{ label: '返回' }] : [{ label: '打开', selected: true }]
  const path = f.path + '.csv'
  await writeFile(path, 'id,task,expect\n<script>,点击打开,不存在\nB,确认打开,打开处于选中状态\n')
  const out = await nonzero(f, 1, path, '--device', f.device, '--app', app)
  const data = JSON.parse(await readFile(out.file))
  assert.equal(data.cases[0].reason, 'expected_result_missing')
  assert.equal(data.cases[1].status, 'pass')
  assert.equal(f.state.taps, 2)
  assert.equal(out.summary.fail, 1)
  const html = await readFile(out.html, 'utf8')
  assert.ok(html.includes('&lt;script&gt;') && !html.includes('<script>'))
})

test('Markdown 模型模式无法恢复初始页时终止且标出未运行行', async t => {
  const f = await fixture(t)
  const path = f.path + '.md'
  await writeFile(path, '# 测试\n| 用例编号 | 测试目标 | 预期结果 |\n|---|---|---|\n| A | 帮我去详情页 | 已打开 |\n| B | 回首页 | 打开 |\n')
  const out = await nonzero(f, 3, path, '--device', f.device, '--app', app, '--planner', 'model', '--allow-ui')
  assert.equal(out.reason, 'recovery_failed')
  const data = JSON.parse(await readFile(out.file))
  assert.equal(data.cases[0].recovery.reason, 'target_not_found')
  assert.equal(data.cases[0].testStatus, 'pass')
  assert.equal(out.summary.error, 1)
  assert.equal(data.cases[1].status, 'skipped')
  assert.equal(f.state.taps, 1)
  assert.equal(f.state.prompts.length, 2)
})

for (const [visual, reason] of [['无回退', 'visual_reverted'], ['无白屏', 'white_screen']]) {
  test('实时测试集保存失败帧并恢复，检查' + visual, streaming, async t => {
    const f = await fixture(t)
    const path = f.path + '.csv'
    await writeFile(path, 'id,task,expect,visual\nA,点击打开,返回,' + visual + '\nB,确认打开,打开,无\n')
    f.state.roots = () => f.state.taps % 2 ? [{ label: '返回' }] : [{ label: '打开' }]
    let index = 0
    f.state.streamUrl = await feed(t, 'mpjpeg', () => f.state.taps === 1 ? Number(++index !== 5) : 0)
    const out = await nonzero(f, 1, path, '--device', f.device, '--app', app, '--live', '--evidence')
    const report = JSON.parse(await readFile(out.file))
    assert.equal(report.cases[0].reason, reason)
    assert.equal(report.cases[1].status, 'pass')
    assert.equal(f.state.calls.includes('screenshot'), false)
    const image = PNG.sync.read(await readFile(join(dirname(out.file), 'case-1', report.cases[0].steps[0].evidence)))
    assert.equal(image.width, 33)
    assert.equal(image.data[0] > 220, visual === '无白屏')
  })
}

test('没有采样的视觉用例需要复核，选中断言独立判断', async t => {
  const f = await fixture(t)
  const path = f.path + '.csv'
  await writeFile(path, 'id,task,expect,visual\nA,确认打开,打开,无回退\n')
  const result = await nonzero(f, 2, path, '--device', f.device, '--app', app)
  assert.equal(result.summary.review, 1)
  await writeFile(path, 'id,task,expect\nB,确认打开,打开处于选中状态\n')
  const failed = await nonzero(f, 1, path, '--device', f.device, '--app', app)
  assert.equal(failed.summary.fail, 1)
  assert.equal(f.state.taps, 0)
})

function observeReply(content, finding) {
  const { window } = JSON.parse(content[0].text)
  return { finding, fromSeq: window.frames[0], toSeq: window.frames.at(-1) }
}

async function observeResult(f, exit, ...args) {
  const result = await f.call('observe', '--task', '检查流式输出是否持续居底', '--seconds', '2', ...args)
    .then(out => { assert.equal(exit, 0); return out }, err => {
      assert.equal(err.code, exit, err.stderr || err.stdout)
      return f.track(JSON.parse(err.stdout))
    })
  return result
}

test('observe 未授权、无视频源或区域无效时不连接设备或模型', async t => {
  const f = await fixture(t)
  assert.equal((await observeResult(f, 3, '--device', f.device, '--live')).reason, 'screen_permission_required')
  assert.equal((await observeResult(f, 3, '--allow-screen')).reason, 'stream_required')
  assert.equal((await observeResult(f, 3, '--region', '0,0,2,1', '--allow-screen')).reason, 'invalid_command')
  assert.deepEqual(f.state.calls, [])
  assert.deepEqual(f.state.prompts, [])
})

test('observe 等待模型时保留一帧闪烁，采集结束后提交尾窗且只上传选区', streaming, async t => {
  const f = await fixture(t)
  const { state } = f
  let during = 0
  let firstDone = false
  let overlap = false
  const url = await feed(t, 'mpjpeg', () => state.prompts.length ? Number(++during === 3) : 0)
  state.onModel = async () => {
    if (state.prompts.length === 1) {
      await wait(1300)
      firstDone = true
    } else if (!firstDone) overlap = true
  }
  state.observe = content => {
    return observeReply(content, state.prompts.length === 1 ? 'idle' : 'flicker')
  }
  const out = await observeResult(f, 1, '--allow-screen', '--stream-url', url,
    '--region', '0.25,0,0.5,0.5', '--evidence')
  const report = JSON.parse(await readFile(out.file))
  assert.deepEqual(state.calls, [])
  assert.equal(overlap, false)
  assert.equal(out.summary.findings[0].finding, 'flicker')
  assert.equal(report.released, true)
  assert.equal(report.status, 'fail')
  assert.equal(out.summary.requests, 2)
  assert.equal(out.summary.anomalies, 1)
  assert.equal(out.summary.changedFrames, 2)
  assert.ok(report.samples.every((s, i) => s.seq === i + 1))
  const content = state.prompts[1][1].content
  const { task, previous, window } = JSON.parse(content[0].text)
  assert.equal(task, '检查流式输出是否持续居底')
  assert.equal(previous.finding, 'idle')
  assert.equal(window.frames[0], report.windows[0].frames.at(-1))
  assert.ok(window.frames.length <= 6)
  const values = []
  for (const [i, seq] of window.frames.entries()) {
    const sample = JSON.parse(content[1 + i * 2].text)
    assert.deepEqual(sample, report.samples[seq - 1])
    const bytes = Buffer.from(content[2 + i * 2].image_url.url.split(',')[1], 'base64')
    assert.deepEqual(bytes, await readFile(join(dirname(out.file), 'frame-' + seq + '.png')))
    const image = PNG.sync.read(bytes)
    assert.deepEqual([image.width, image.height], [32, 24])
    values.push(image.data[0] > 200)
  }
  const flash = window.frames[values.indexOf(true)]
  assert.equal(report.samples[flash].reverted, true)
  assert.ok(report.samples.at(-1).seq - flash > report.stream.capacity)
  assert.equal(values[0], false)
  assert.equal(values.at(-1), false)
  assert.ok(!JSON.stringify(report).includes(task))
  const html = await readFile(out.html, 'utf8')
  assert.ok(html.includes('id="frame-' + flash + '"'))
  assert.ok(!html.includes('data:video/mp4;base64,'))
  assert.ok(!html.includes(task))
  t.diagnostic(JSON.stringify({ summary: out.summary, frames: window.frames, flash }))
})

test('observe 静止画面即使模型说正常也需复核，自动发现只探测设备', streaming, async t => {
  const f = await fixture(t)
  f.state.streamUrl = await feed(t, 'mpjpeg', () => 0)
  f.state.observe = content => observeReply(content, 'normal')
  const out = await observeResult(f, 2, '--allow-screen', '--live', '--device', f.device)
  assert.equal(out.reason, 'no_observed_activity')
  const html = await readFile(out.html, 'utf8')
  assert.ok(!html.includes('base64,'))
  assert.ok(html.includes('no_observed_activity'))
  assert.equal(out.summary.requests, 1)
  assert.deepEqual(f.state.calls, ['list-devices'])
})

test('observe 拒绝不属于本窗口的结论，断开视频并释放锁', streaming, async t => {
  const f = await fixture(t)
  const url = await feed(t, 'h264', () => 0)
  f.state.observe = () => ({ finding: 'normal', fromSeq: 1, toSeq: 999 })
  const out = await observeResult(f, 3, '--allow-screen', '--stream-url', url)
  assert.equal(out.reason, 'invalid_observation_range')
  assert.equal(JSON.parse(await readFile(out.file)).released, true)
  assert.equal(f.state.prompts.length, 1)
})

test('observe 真实 H.264 变化提交跨窗口轨迹，正常结论不保存图片', streaming, async t => {
  const f = await fixture(t)
  let index = 0
  const url = await feed(t, 'h264', () => Number(++index > 6))
  f.state.observe = content => observeReply(content, 'normal')
  const out = await observeResult(f, 0, '--stream-url', url, '--allow-screen')
  assert.equal(out.status, 'pass')
  const report = JSON.parse(await readFile(out.file))
  assert.ok(report.windows.every(w => !w.evidence))
  const first = JSON.parse(f.state.prompts[0][1].content[0].text)
  assert.ok(first.trajectory.length <= 16)
  assert.equal(first.trajectory.reduce((n, x) => n + x.changes, 0), 1)
  assert.equal(out.summary.changedFrames, 1)
  assert.equal(report.stream.source, 'h264')
  await assert.rejects(readFile(join(dirname(out.file), 'frame-1.png')), { code: 'ENOENT' })
})

test('observe 采样空洞覆盖模型的正常判断', streaming, async t => {
  const f = await fixture(t)
  let index = 0
  const url = await feed(t, 'mpjpeg', () => {
    index++
    if (index > 8 && index < 16) return undefined
    return Number(index > 6)
  })
  f.state.observe = content => observeReply(content, 'normal')
  const out = await observeResult(f, 2, '--stream-url', url, '--allow-screen')
  assert.equal(out.reason, 'sampling_gap')
  assert.ok(out.summary.maxGapMs > 250)
})

test('observe 在模型等待期间断流，不能补截图或输出成功', streaming, async t => {
  const f = await fixture(t)
  const url = await feed(t, 'mpjpeg', () => f.state.prompts.length ? null : 0)
  f.state.onModel = async () => wait(700)
  f.state.observe = content => observeReply(content, 'normal')
  const out = await observeResult(f, 3, '--stream-url', url, '--allow-screen')
  assert.equal(out.reason, 'stream_disconnected')
  assert.equal(f.state.prompts.length, 1)
  assert.deepEqual(f.state.calls, [])
})

test('observe 连续观察时上一轮异常不会被后续正常结果覆盖', streaming, async t => {
  const f = await fixture(t)
  let i = 0
  const url = await feed(t, 'mpjpeg', () => Number(++i >= 6 && i < 26))
  f.state.observe = content => observeReply(content, f.state.prompts.length === 1 ? 'jump' : 'normal')
  const out = await f.call('observe', '--task', '检查跳动', '--seconds', '4', '--allow-screen',
    '--stream-url', url).then(() => assert.fail('覆盖前轮异常'), err => f.track(JSON.parse(err.stdout)))
  assert.equal(out.status, 'fail')
  assert.equal(out.summary.anomalies, 1)
  const report = JSON.parse(await readFile(out.file))
  assert.ok(report.windows.length >= 2)
  assert.equal(report.windows[0].result.finding, 'jump')
  assert.equal(report.windows.at(-1).result.finding, 'normal')
  assert.equal(report.windows[1].frames[0], report.windows[0].frames.at(-1))
  assert.ok(report.windows[1].endMs < 3000)
  assert.equal(out.summary.resumptions, 1)
})

test('observe 停止时取消等待中的模型请求并释放锁', streaming, async t => {
  const f = await fixture(t)
  const url = await feed(t, 'mpjpeg', () => 0)
  let release
  const blocked = new Promise(resolve => { release = resolve })
  f.state.onModel = () => blocked
  f.state.observe = content => observeReply(content, 'normal')
  const proc = spawn(binary, ['observe', '--task', '检查滚动', '--allow-screen', '--stream-url', url],
    { env: f.env, timeout: 10000 })
  const exited = once(proc, 'close')
  const output = []
  proc.stdout.on('data', chunk => output.push(chunk))
  try {
    const [line] = await once(createInterface({ input: proc.stderr }), 'line')
    const id = line.split(' ').at(-1)
    f.track({ id })
    for (let i = 0; i < 100 && !f.state.prompts.length; i++) await wait(30)
    assert.equal(f.state.prompts.length, 1)
    assert.equal((await f.call('stop', id)).stopRequested, true)
    assert.equal((await exited)[0], 4)
    const report = JSON.parse(await readFile(JSON.parse(Buffer.concat(output)).file))
    assert.equal(report.status, 'stopped')
    assert.equal(report.released, true)
    assert.equal(f.state.prompts.length, 1)
  } finally {
    release()
  }
})

const streamingGoal = '帮我看看 示例助手 流式输出是否流畅持续居底'
const watchPlan = { kind: 'observe', seconds: 2, platform: null }
const located = { state: 'ready', region: { x: 0, y: 0.25, width: 1, height: 0.5 } }

async function askExit(f, code, ...args) {
  return f.call(...args).then(() => assert.fail('意外成功'), err => {
    assert.equal(err.code, code, err.stderr || err.stdout)
    return f.track(JSON.parse(err.stdout))
  })
}

test('一句话自动发现设备并定位消息区，定位耗时超过缓冲仍按实际帧号报告', streaming, async t => {
  const f = await fixture(t)
  const { state } = f
  f.env.MVA_ALLOW_SCREEN = '1'
  f.env.MVA_EVIDENCE = '1'
  state.devices = [
    { platform: 'ios', kind: 'simulator', state: 'Shutdown', udid: randomUUID() },
    { platform: 'android', kind: 'emulator', state: 'device', serial: 'other', claim: 'another session' },
    { platform: 'ios', kind: 'simulator', state: 'Booted', udid: f.device }
  ]
  let sinceReady = 0
  state.streamUrl = await feed(t, 'mpjpeg', () => state.ready ? Number(++sinceReady === 5) : 0)
  state.reply = async messages => {
    if (state.prompts.length === 1) return watchPlan
    if (state.prompts.length === 2) {
      await wait(650)
      state.ready = true
      return located
    }
    return observeReply(messages[1].content, state.prompts.length === 3 ? 'detached' : 'idle')
  }
  const out = await askExit(f, 1, streamingGoal)
  assert.match(out.answer, /脱离底部/)
  assert.deepEqual(state.calls, ['list-devices', 'list-devices'])
  const report = JSON.parse(await readFile(out.file))
  assert.equal(report.durationMs, 2000)
  assert.equal(report.samples[0].ms, 0)
  assert.ok(report.samples[0].seq > report.stream.capacity)
  assert.equal(report.summary.findings[0].fromMs, 0)
  assert.deepEqual(report.region, located.region)
  assert.deepEqual(state.prompts[0][1].content, [{ type: 'text', text: streamingGoal }])
  for (const [i, msg] of state.prompts.slice(1).entries()) {
    const pngs = msg[1].content.filter(c => c.type === 'image_url')
    assert.ok(pngs.length > 0)
    for (const img of pngs) {
      const decoded = PNG.sync.read(Buffer.from(img.image_url.url.split(',')[1], 'base64'))
      assert.equal(decoded.height, i === 0 ? 48 : 24)
    }
  }
  assert.ok(!JSON.stringify(report).includes(streamingGoal))
  assert.ok(report.windows[0].evidence.length >= 2)
})

test('一句话没有权限、非法计划和设备歧义时均不采集或操作', async t => {
  const f = await fixture(t)
  let plan = watchPlan
  f.state.reply = () => plan
  assert.equal((await askExit(f, 3, streamingGoal)).reason, 'screen_permission_required')
  plan = { kind: 'task' }
  assert.equal((await askExit(f, 3, '打开详情')).reason, 'action_permission_required')
  plan = { ...watchPlan, seconds: 0 }
  f.env.MVA_ALLOW_SCREEN = '1'
  assert.equal((await askExit(f, 3, streamingGoal)).reason, 'invalid_observation_duration')
  plan = { ...watchPlan, allowActions: true }
  assert.equal((await askExit(f, 3, streamingGoal)).reason, 'invalid_model_reply')
  assert.deepEqual(f.state.calls, [])
  plan = watchPlan
  f.state.devices = [1, 2].map(n => ({ platform: 'android', state: 'device', serial: String(n) }))
  assert.equal((await askExit(f, 3, streamingGoal)).reason, 'ambiguous_device')
  assert.deepEqual(f.state.calls, ['list-devices'])
  assert.ok(f.state.prompts.every(m => m[1].content.length === 1))
})

test('一句话导航沿用前台绑定和原有动作复核', async t => {
  const f = await fixture(t)
  f.state.reply = () => f.state.prompts.length === 1 ? { kind: 'task', platform: 'ios' }
    : { action: f.state.taps ? 'done' : 'tap', ref: 1 }
  const out = await f.call('ask', '打开详情', '--allow-ui', '--allow-actions')
  assert.equal(out.status, 'pass')
  assert.match(out.answer, /已完成/)
  assert.ok(f.state.calls.includes('foreground-app'))
  assert.equal(f.state.taps, 1)
  assert.ok(f.state.prompts.every(msg => msg[1].content.length === 1))
})

test('一句话先导航再重新定位，未确认目标不进入观察', streaming, async t => {
  const f = await fixture(t)
  const { state } = f
  state.streamUrl = await feed(t, 'mpjpeg', () => Number(state.taps > 0))
  const replies = [watchPlan, { state: 'navigate', target: '示例助手' },
    { action: 'tap', ref: 1 }, { action: 'done', ref: 1 }, { state: 'unknown' }]
  state.reply = () => replies.shift()
  const out = await askExit(f, 3, 'ask', streamingGoal, '--allow-actions', '--allow-screen', '--allow-ui')
  assert.equal(out.reason, 'observation_target_not_found')
  assert.equal(state.taps, 1)
  assert.equal(replies.length, 0)
  assert.equal(JSON.parse(await readFile(out.file)).argentRelease, 'released')
  assert.equal(state.owner, undefined)
})

test('一句话观察过程中追问回看，回放有独立的时间范围和判断', streaming, async t => {
  const f = await fixture(t)
  f.env.MVA_ALLOW_SCREEN = '1'
  let i = 0
  f.env.MVA_STREAM_URL = await feed(t, 'mpjpeg', () => Number(++i === 9))
  const question = '刚才好像跳了一下，帮我回看一下'
  f.state.reply = async messages => {
    if (f.state.prompts.length === 1) return watchPlan
    if (f.state.prompts.length === 2) return located
    const content = messages[1].content
    const context = JSON.parse(content[0].text)
    if (context.followup) return observeReply(content, 'jump')
    if (f.state.prompts.length === 3) {
      child.stdin.write(question + '\n')
      await wait(450)
    }
    return observeReply(content, 'normal')
  }
  const child = spawn(binary, [], { env: f.env, timeout: 10000 })
  const exited = once(child, 'close')
  const stdout = []
  child.stdout.on('data', b => stdout.push(b))
  child.stdin.write(streamingGoal + '\n')
  const [code] = await exited
  const out = f.track(JSON.parse(Buffer.concat(stdout)))
  assert.equal(code, 2, JSON.stringify(out))
  assert.equal(out.reason, 'replay_anomaly')
  const report = JSON.parse(await readFile(out.file))
  assert.equal(report.replays.length, 1)
  assert.match(report.replays[0].answer, /异常跳动/)
  assert.ok(report.replays[0].frames.includes(9))
  assert.ok(report.replays[0].endMs < report.samples.at(-1).ms)
  assert.ok(!JSON.stringify(report).includes(question))
  assert.equal(report.windows[0].result.finding, 'normal')
  assert.deepEqual(f.state.calls, [])
})

test('一句话默认只输出中文结论与报告路径，读数不写入报告', async t => {
  const f = await fixture(t)
  delete f.env.MVA_JSON
  f.env.MVA_ALLOW_UI = '1'
  f.env.MVA_ALLOW_ACTIONS = '1'
  f.state.roots = () => [{ label: '系统版本', value: '26.5' }]
  f.state.reply = () => f.state.prompts.length === 1 ? { kind: 'task' }
    : { action: f.state.prompts.length === 2 ? 'read' : 'done', ref: 1 }
  const { stdout } = await run(binary, ['帮我读一下系统版本'], { env: f.env, timeout: 12000 })
  assert.match(stdout, /系统版本为26.5/)
  assert.ok(!stdout.includes('{'))
  const file = stdout.trim().split('报告  ').at(-1)
  assert.equal(file.endsWith('report.html'), true)
  const html = await readFile(file, 'utf8')
  const report = f.track(JSON.parse(await readFile(join(dirname(file), 'report.json'))))
  assert.ok(!html.includes('26.5') && !html.includes('帮我读一下系统版本'))
  assert.ok(!JSON.stringify(report).includes('26.5'))
  assert.equal(f.state.taps, 0)
})

test('一句话先导航到目标再持续观察，观察期间不再派发点击', streaming, async t => {
  const f = await fixture(t)
  const { state } = f
  let observed = 0
  state.streamUrl = await feed(t, 'mpjpeg', () => state.ready ? Number(++observed <= 8) : Number(state.taps > 0))
  const replies = [watchPlan, { state: 'navigate', target: '示例助手' },
    { action: 'tap', ref: 1 }, { action: 'done', ref: 1 }, located]
  state.reply = messages => {
    if (!replies.length) return observeReply(messages[1].content, 'normal')
    const response = replies.shift()
    if (response === located) state.ready = true
    return response
  }
  const out = await f.call('ask', streamingGoal, '--allow-actions', '--allow-screen', '--allow-ui')
  const report = JSON.parse(await readFile(out.file))
  assert.equal(report.status, 'pass')
  assert.equal(state.taps, 1)
  assert.deepEqual(report.steps.map(step => step.action), ['tap', 'done'])
  assert.deepEqual(report.region, located.region)
  assert.equal(report.summary.changedFrames, 1)
  assert.equal(report.samples[0].seq, report.windows[0].frames[0])
  assert.ok(report.samples[0].seq > 1)
  assert.ok(!state.calls.includes('screenshot'))
})

test('观察报告内嵌无声选区录像，按真实时间回放，保留独立 JSON', streaming, async t => {
  const f = await fixture(t)
  let i = 0
  const url = await feed(t, 'mpjpeg', () => Number(++i > 10))
  f.state.observe = content => observeReply(content, 'normal')
  const out = await observeResult(f, 0, '--stream-url', url, '--allow-screen',
    '--region', '0,0.25,0.5,0.5', '--video')
  const report = JSON.parse(await readFile(out.file))
  const html = await readFile(out.html, 'utf8')
  assert.equal(report.video, 'observation.mp4')
  assert.ok(!html.includes('data:image/png;base64,'))
  const b64 = html.match(/data:video\/mp4;base64,([^<]+)/)[1]
  const path = join(dirname(out.file), report.video)
  assert.deepEqual(Buffer.from(b64, 'base64'), await readFile(path))
  const { stdout } = await run('ffprobe', ['-v', 'error', '-show_streams', '-of', 'json', path])
  const { streams } = JSON.parse(stdout)
  assert.equal(streams.length, 1)
  const [video] = streams
  assert.deepEqual([video.width, video.height, video.codec_name], [32, 24, 'h264'])
  assert.equal(Number(video.duration), 2)
  const { stdout: pixels } = await run('ffmpeg', ['-loglevel', 'error', '-i', path, '-vf', 'scale=1:1',
    '-pix_fmt', 'gray', '-f', 'rawvideo', '-'], { encoding: 'buffer' })
  const transition = report.samples.find(s => s.changedPpm > 0)
  assert.ok(Math.abs(pixels.findIndex(v => v > 128) * 1000 / 30 - transition.ms) <= 34)
  const data = JSON.parse(html.match(/<script id="data"[^>]*>([^<]*)<\/script>/)[1])
  assert.deepEqual(data.samples, report.samples)
  assert.equal(data.status, 'pass')
})
