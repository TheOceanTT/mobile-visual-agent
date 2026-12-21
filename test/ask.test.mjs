import test from 'node:test'
import assert from 'node:assert/strict'
import { once } from 'node:events'
import { spawn } from 'node:child_process'
import { readFile } from 'node:fs/promises'
import { join, dirname } from 'node:path'
import { randomUUID } from 'node:crypto'
import { setTimeout as wait } from 'node:timers/promises'
import { PNG } from 'pngjs'
import { binary } from '../cli.mjs'
import { app, run, fixture, askExit } from './support/cli.mjs'
import { feed, streaming, streamingGoal, watchPlan, located, observeReply } from './support/stream.mjs'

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
