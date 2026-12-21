import test from 'node:test'
import assert from 'node:assert/strict'
import { once } from 'node:events'
import { spawn } from 'node:child_process'
import { mkdir, writeFile, readFile, rm } from 'node:fs/promises'
import { join, dirname } from 'node:path'
import { randomUUID } from 'node:crypto'
import { createInterface } from 'node:readline'
import { setTimeout as wait } from 'node:timers/promises'
import { binary } from '../cli.mjs'
import { helperPath, phoneTree } from '../src/driver/iphone.mjs'
import { configureArgent } from '../src/driver/argent-server.mjs'
import { app, description, iphone, askExit } from './support/cli.mjs'
import { feed, streaming, streamingGoal, watchPlan, located, observeResult, observeReply } from './support/stream.mjs'

test('iPhone 发现、操作和释放复用带认证的常驻服务，显式连接优先', async t => {
  const f = await iphone(t)
  const { state, env } = f
  const home = env.ARGENT_HOME_DIR
  const url = env.ARGENT_TOOLS_URL
  state.token = randomUUID()
  const server = { managed: 'cli', host: '127.0.0.1', port: Number(new URL(url).port), pid: process.pid, token: state.token }
  await writeFile(join(home, 'tool-server-aaaaaaaaaaaa.json'), JSON.stringify(server))
  await writeFile(join(home, 'tool-server-bbbbbbbbbbbb.json'), JSON.stringify({ ...server, managed: 'autospawn', port: 1 }))
  for (const key of ['ARGENT_TOOLS_URL', 'ARGENT_CLOUD_URL', 'ARGENT_CLOUD_API_KEY', 'ARGENT_CLOUD_SESSION', 'SIM_REMOTE_SESSION']) delete env[key]
  const result = await f.call('run', '--app', app, '--mode', 'inspect')
  assert.equal(state.calls.filter(m => m === 'list-devices').length, 2)
  assert.equal(state.launchArgs.udid, f.device)
  assert.equal(state.owner, undefined)
  assert.equal(state.releases[0].session, result.id)
  assert.ok(!(await readFile(result.file, 'utf8')).includes(state.token))
  await writeFile(join(home, 'tool-server-cccccccccccc.json'), JSON.stringify({ ...server, port: 2 }))
  assert.equal((await askExit(f, 3, 'run', '--mode', 'probe')).reason, 'ambiguous_argent_server')
  env.ARGENT_TOOLS_URL = url
  env.ARGENT_AUTH_TOKEN = state.token
  await f.call('run', '--mode', 'probe')
})

test('没有常驻服务时只加载私有 Team ID，保留环境变量、云端和 link 的优先级', async t => {
  const { env: { ARGENT_HOME_DIR } } = await iphone(t)
  const env = { ARGENT_HOME_DIR }
  const path = join(ARGENT_HOME_DIR, 'mobile-visual-agent.env')
  await writeFile(path, 'ARGENT_IOS_TEAM_ID=EXAMPLE123\nARGENT_TOOLS_URL=http://example.invalid')
  await configureArgent(env)
  assert.deepEqual(env, { ARGENT_HOME_DIR, ARGENT_IOS_TEAM_ID: 'EXAMPLE123' })
  await writeFile(path, 'ARGENT_IOS_TEAM_ID=bad')
  await configureArgent(env)
  assert.equal(env.ARGENT_IOS_TEAM_ID, 'EXAMPLE123')
  await assert.rejects(configureArgent({ ARGENT_HOME_DIR }), /invalid_ios_team_id/)
  await configureArgent({ ARGENT_HOME_DIR, ARGENT_CLOUD_SESSION: 'test' })
  await writeFile(join(ARGENT_HOME_DIR, 'link.json'), '{}')
  await configureArgent({ ARGENT_HOME_DIR })
})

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

test('iPhone --live 转场尾帧变化后停发，等目标稳定再长按一次', streaming, async t => {
  const f = await iphone(t)
  let ticks = 0
  const url = await feed(t, 'mpjpeg', () => {
    if (!f.state.taps) return 0
    return ++ticks <= 7 ? ticks % 2 : undefined
  })
  const closed = await captureHelper(f, { event: 'ready', device: "Test's iPhone", port: Number(new URL(url).port) })
  await writeFile(f.path, JSON.stringify({ version: 1, name: 'Transition', app, steps: [
    { tap: { id: 'go' }, expect: [{ label: '已打开' }] },
    { longPress: { id: 'go' }, expect: [{ label: '已打开' }] }
  ] }))
  const out = await f.call('run', '--device', f.device, '--case', f.path, '--live')
  const report = JSON.parse(await readFile(out.file))
  assert.equal(report.status, 'pass')
  assert.equal(report.stream.onChange, true)
  assert.equal(report.stream.keyframes, 8)
  assert.equal(f.state.taps, 1)
  assert.deepEqual(f.state.operations.map(([method]) => method), ['gesture-custom'])
  assert.equal(f.state.calls.includes('screenshot'), false)
  await closed()
})
