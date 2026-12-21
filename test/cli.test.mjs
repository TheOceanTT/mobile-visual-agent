import test from 'node:test'
import assert from 'node:assert/strict'
import { once } from 'node:events'
import { spawn } from 'node:child_process'
import { readFile } from 'node:fs/promises'
import { join, dirname } from 'node:path'
import { randomUUID } from 'node:crypto'
import { createInterface } from 'node:readline'
import { setTimeout as wait } from 'node:timers/promises'
import { PNG } from 'pngjs'
import { binary } from '../cli.mjs'
import { app, fixture, askExit } from './support/cli.mjs'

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

test('自然语言长按、滑动、滚动和输入通过真实 Argent 客户端，草稿不进报告', async t => {
  const f = await fixture(t)
  const { state, device } = f
  const text = { type: 'android.widget.TextView', role: 'StaticText' }
  state.devices = [{ platform: 'android', kind: 'device', state: 'device', serial: device }]
  state.roots = () => [
    [{ ...text, label: '第一条问候' }, { ...text, label: '第二条问候' }],
    [{ type: 'ListView', identifier: '列表' }],
    [{ type: 'ScrollView', label: '历史' }],
    [{ type: 'android.widget.EditText', identifier: '搜索框', focused: true, label: 'private', editable: true }],
    [{ label: '搜索结果' }]
  ][state.operations?.length ?? 0]
  const task = '长按第2条包含问候，向左滑动列表，向下滚动历史，在搜索框输入「你好，世界」'
  const result = await f.call('run', '--task', task, '--app', app, '--expect', '搜索结果')
  const [[method, press], [, swipe], [, scroll], [key, input]] = state.operations
  assert.equal(method, 'gesture-custom')
  assert.deepEqual(press.events, [{ type: 'Down', x: 0.35, y: 0.35, delayMs: 0 }, { type: 'Up', x: 0.35, y: 0.35, delayMs: 800 }])
  assert.ok(swipe.fromX > swipe.toX && swipe.momentum)
  assert.ok(scroll.fromY < scroll.toY && !scroll.momentum)
  assert.equal(key, 'keyboard')
  assert.deepEqual(input, { udid: device, text: '你好，世界' })
  for (const path of [result.file, result.html]) assert.doesNotMatch(await readFile(path, 'utf8'), /private|你好，世界/)
})

test('ask 编排长按菜单和联动正文检查，HTML 只嵌入授权的前后裁片', async t => {
  const f = await fixture(t)
  const { state } = f
  const body = { identifier: 'body', type: 'StaticText', frame: { x: 0, y: 0.7, width: 0.75, height: 0.25 } }
  state.roots = () => [{ ...body, label: state.taps ? '目标文案' : '原有文案' },
    ...(state.operations ? [{ label: state.taps ? '还原' : '切换' }] : [])]
  const replies = [{ kind: 'task', platform: 'ios' }, { action: 'longPress', ref: 1 },
    { action: 'tap', ref: 2, watch: { ref: 1, text: '目标文案' } }, { action: 'done', ref: 1 }]
  state.reply = () => replies.shift()
  const out = await f.call('ask', '长按正文，点击切换并检查正文变为目标文案', '--allow-actions', '--allow-ui', '--evidence')
  assert.equal(out.status, 'pass')
  assert.equal(state.taps, 1)
  assert.equal(replies.length, 0)
  const html = await readFile(out.html, 'utf8')
  assert.match(html, /id="step-2-before">data:image/)
  assert.match(html, /id="step-2-after">data:image/)
  assert.doesNotMatch(html, /目标文案|原有文案/)
})
