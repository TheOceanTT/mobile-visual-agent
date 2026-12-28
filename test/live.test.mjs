import test from 'node:test'
import assert from 'node:assert/strict'
import { writeFile, readFile } from 'node:fs/promises'
import { join, dirname } from 'node:path'
import { randomUUID } from 'node:crypto'
import { setTimeout as wait } from 'node:timers/promises'
import { PNG } from 'pngjs'
import { app, fixture } from './support/cli.mjs'
import { feed, streaming } from './support/stream.mjs'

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
  const html = await readFile(result.html, 'utf8')
  const data = JSON.parse(html.match(/<script id="data"[^>]*>([^<]*)<\/script>/)[1])
  const [action] = data.steps
  const reverted = action.timeline.filter(frame => frame.state === 'before')
  assert.deepEqual(reverted, [{ ms: step.live[step.process.firstDifference - 1].ms, state: 'before' }])
  assert.equal(reverted[0].ms, action.anomalyMs)
  assert.equal(action.timeline.at(-1).state, 'after')
  assert.doesNotMatch(html, /<(script|link)[^>]+(src|href)=/i)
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

test('独立观察目标随 MJPEG 重定位，长回执期间仍检查每帧', streaming, async t => {
  const { state, path, device, call } = await fixture(t)
  const frame = { x: 0.5, y: 0.5, width: 0.5, height: 0.5 }
  state.roots = () => [{ label: state.taps ? '完成' : '切换' },
    { identifier: 'body', type: 'StaticText', label: '内容', ...(state.taps ? { frame } : {}) }]
  state.onTap = () => wait(600)
  await writeFile(path, JSON.stringify({ version: 1, name: 'watch', app, steps: [
    { tap: { label: '切换' }, watch: { target: { id: 'body' } }, expect: [{ label: '完成' }] }
  ] }))
  const url = await feed(t, 'mpjpeg', () => Number(state.taps > 0))
  const result = await call('run', '--device', device, '--case', path, '--stream-url', url)
  const { steps: [step] } = JSON.parse(await readFile(result.file))
  assert.deepEqual(step.watchAfter, frame)
  assert.ok(step.live[0].sourceSeq < step.ackSourceSeq)
  assert.ok(step.live.length > 25)
  assert.equal(state.calls.includes('screenshot'), false)
  assert.doesNotMatch(await readFile(result.html, 'utf8'), /id="step-1-before"/)
})

test('ask --live 使用视频流观察同名正文的第 2 条，操作模型只看到控件', streaming, async t => {
  const { call, state } = await fixture(t)
  state.streamUrl = await feed(t, 'mpjpeg', () => Number(state.taps > 0))
  const frame = { x: 0.2, y: 0.5, width: 0.5, height: 0.25 }
  state.roots = () => [{ identifier: 'body', label: '第一条', type: 'StaticText' },
    { identifier: 'body', label: state.taps ? '新正文' : '第二条', frame, type: 'StaticText' },
    { label: state.taps ? '还原' : '切换' }]
  const replies = [{ kind: 'task' }, { action: 'tap', ref: 3, watch: { ref: 2, nth: 2, text: '新正文' } }, { action: 'done', ref: 2 }]
  state.reply = () => replies.shift()
  const out = await call('ask', '--allow-actions', '--allow-ui', '--live', '点击切换并观察第2个body变化')
  const report = JSON.parse(await readFile(out.file))
  assert.equal(report.steps[0].source, 'video-stream')
  assert.deepEqual(report.steps[0].watchBefore, frame)
  assert.equal(state.calls.includes('screenshot'), false)
  assert.ok(state.prompts.every(msg => msg[1].content.length === 1))
})

for (const [reason,label] of [['ambiguous_selector','详情'],['invalid_condition','发送'],['condition_not_authorized','主页'],['condition_timeout','更多']]) {
  test('条件操作不派发 ' + reason, streaming, async t => {
    const f = await fixture(t)
    f.state.streamUrl = await feed(t, 'mpjpeg', () => 0)
    f.state.roots = () => [{ label:'详情' },{ label:'详情' }]
    f.state.reply = () => ({action:'whenVisible', condition:{action:'tap', label, timeoutMs:350}})
    const result = await f.call('run','--device',f.device,'--app',app,'--task','点击「详情」，点击「更多」',
      '--planner','model','--allow-ui','--live').then(() => assert.fail('意外成功'), e => f.track(JSON.parse(e.stdout)))
    assert.equal(result.reason,reason)
    assert.equal(f.state.taps,0)
    assert.equal(f.state.releases.length,1)
  })
}

test('Android 只有一张无长度 JPEG 时可以启动，条件触发后不补静帧', streaming, async t => {
  const f = await fixture(t)
  let sent = -1
  f.state.devices = [{udid:f.device,platform:'android',kind:'device',state:'device'}]
  f.state.streamUrl = await feed(t,'mpjpeg',() => sent===f.state.taps ? undefined : (sent=f.state.taps),false)
  const out=await f.call('run','--device',f.device,'--app',app,'--live','--task','等待「打开」出现后点击，确认已打开')
  const report=JSON.parse(await readFile(out.file))
  assert.equal(out.status,'pass')
  assert.equal(report.stream.onChange,true)
  assert.equal(report.stream.frames,2)
  assert.equal(f.state.taps,1)
})

test('转场改变目标身份时会取消尚未完成的模型推理', streaming, async t => {
  const f = await fixture(t)
  let moved = false, completed = false
  f.state.streamUrl = await feed(t, 'mpjpeg', () => Number(moved))
  f.state.onModel = async () => { moved = true; await wait(2000); completed = true }
  f.state.roots = () => [{label:moved ? '其他页' : '详情'}]
  const out = await f.call('run','--device',f.device,'--app',app,'--task','打开详情','--live','--planner','model','--allow-ui')
    .then(() => assert.fail('意外成功'), e => f.track(JSON.parse(e.stdout)))
  assert.equal(out.reason,'stale_target')
  assert.equal(completed,false)
  assert.equal(f.state.taps,0)
})

test('收起菜单必须同时看到原页面且菜单已消失，确认后才返回', streaming, async t => {
  const f = await fixture(t)
  let menu = true, returnedEarly = false
  f.state.streamUrl = await feed(t,'mpjpeg',() => f.state.taps % 2)
  f.state.roots = () => f.state.taps === 2 ? [{label:'列表'}] :
    [{label:'标题'}, {label:'返回'}, ...(menu ? [{label:'复制'}] : [])]
  f.state.onTap = () => {
    if (f.state.taps===1) setTimeout(() => {menu=false}, 650)
    else returnedEarly=menu
  }
  await writeFile(f.path,JSON.stringify({version:1,name:'dismiss',app,steps:[
    {tap:{label:'标题'},expect:[{label:'标题'}],expectAbsent:[{label:'复制'}]},
    {tap:{label:'返回'},expect:[{label:'列表'}]}
  ]}))
  const out=await f.call('run','--device',f.device,'--live','--case',f.path)
  const {steps}=JSON.parse(await readFile(out.file))
  assert.equal(out.status,'pass')
  assert.equal(returnedEarly,false)
  assert.equal(f.state.taps,2)
  assert.ok(steps[0].timing.responseMs>=600)
})
