import test from 'node:test'
import assert from 'node:assert/strict'
import { readFile } from 'node:fs/promises'
import { fixture, askExit } from './support/cli.mjs'
import { feed, streaming, observeResult } from './support/stream.mjs'

const goal = '观察直播间 3 秒，检查黑屏和闪烁'
async function setup(t, scenario) {
  const f = await fixture(t)
  delete f.env.VISION_MODEL
  delete f.env.VISION_URL
  Object.assign(f.env, {
    NODE_OPTIONS: '--import=' + new URL('./support/gemini.mjs', import.meta.url).href,
    GEMINI_TEST_LOG: f.path + '.log', GEMINI_TEST_CASE: scenario, GEMINI_API_KEY: 'mock-secret'
  })
  f.log = async () => (await readFile(f.env.GEMINI_TEST_LOG, 'utf8')).trim().split('\n').map(line => JSON.parse(line))
  return f
}

test('Live 必须显式授权，缺密钥时不调用模型或设备，ask 不隐式改用 Gemini', async t => {
  const f = await setup(t, 'blocked')
  assert.equal((await askExit(f, 3, 'live', goal)).reason, 'screen_permission_required')
  assert.equal((await askExit(f, 3, 'ask', goal, '--allow-screen')).reason, 'missing_model_config')
  delete f.env.GEMINI_API_KEY
  assert.equal((await askExit(f, 3, 'live', goal, '--allow-screen')).reason, 'missing_gemini_api_key')
  await assert.rejects(f.log(), { code: 'ENOENT' })
  assert.deepEqual(f.state.calls, [])
})

test('Gemini Live 用单独会话定位整屏，持续上传选区、拼图和工具回执', streaming, async t => {
  const f = await setup(t, 'watch')
  let frame = 0
  const url = await feed(t, 'mpjpeg', () => Number(++frame % 30 >= 15))
  const out = await f.call('live', goal, '--allow-screen', '--stream-url', url, '--evidence')
  const report = JSON.parse(await readFile(out.file))
  const log = await f.log()
  const setups = log.filter(item => item.model)
  assert.equal(setups.length, 3)
  assert.ok(setups.every(item => item.model === 'models/gemini-live-1' && item.tool === 'submit_result'))
  assert.ok(setups.every(item => item.behavior === 'NON_BLOCKING'))
  assert.deepEqual(setups[0].parameters.required, ['kind'])
  assert.deepEqual(setups[1].parameters.required, ['result'])
  assert.deepEqual(setups[2].parameters.required, ['finding', 'fromSeq', 'toSeq'])
  assert.equal(setups[2].parameters.properties.fromSeq.type, 'INTEGER')
  assert.ok(setups[2].parameters.properties.finding.enum.includes('flicker'))
  assert.ok(log.filter(item => item.acknowledged).every(item => item.scheduling === 'SILENT'))
  const watch = log.filter(item => item.pid === setups.at(-1).pid)
  assert.equal(log.find(item => item.width).height, 48)
  assert.equal(watch[1].height, 24)
  assert.equal(report.gemini.videoFrames, watch.filter(item => item.mime === 'image/png').length)
  assert.ok(report.gemini.videoFrames >= 3)
  assert.ok(report.summary.frames > report.gemini.videoFrames)
  assert.ok(report.windows.length >= 2)
  assert.deepEqual(watch.filter(item => item.frames).map(item => item.frames), report.windows.map(w => w.frames))
  assert.equal(watch.filter(item => item.acknowledged === 'call').length, report.windows.length)
  for (const [i, item] of watch.entries()) {
    if (item.frames) {
      assert.equal(watch[i - 1].width, 64 * Math.min(3, item.frames.length))
      assert.equal(watch[i - 1].height, 24 * Math.ceil(item.frames.length / 3))
    }
  }
  assert.ok(!JSON.stringify(report).includes('mock-secret'))
  assert.ok(!(await readFile(out.html, 'utf8')).includes('mock-secret'))
  assert.deepEqual(f.state.calls, [])
})

test('Gemini Live 等待模型时仍上传实时选区，静止画面不会误判为通过', streaming, async t => {
  const f = await setup(t, 'slow')
  const url = await feed(t, 'mpjpeg', () => 0)
  const out = await askExit(f, 2, 'observe', '--gemini', '--allow-screen', '--stream-url', url,
    '--seconds', '5', '--task', goal, '--region', '0,0,0.5,1')
  assert.equal(out.reason, 'no_observed_activity')
  const log = await f.log()
  const during = log.slice(log.findIndex(item => item.acknowledged) + 1, log.findIndex(item => item.completed))
  assert.ok(during.some(item => item.width === 32 && item.height === 48))
  assert.equal(out.summary.requests, 1)
  assert.ok(out.summary.frames > 40)
})

test('Gemini Live 的动作仍需 UI 和操作权限', async t => {
  const f = await setup(t, 'task')
  assert.equal((await askExit(f, 3, 'live', '打开详情', '--allow-screen')).reason, 'action_permission_required')
  assert.equal((await askExit(f, 3, 'live', '打开详情', '--allow-screen', '--allow-actions')).reason, 'ui_permission_required')
  assert.deepEqual(f.state.calls, [])
})

test('Gemini Live 通过已有执行器点击并释放 Argent', streaming, async t => {
  const f = await setup(t, 'task')
  f.state.streamUrl = await feed(t, 'mpjpeg', () => Number(f.state.taps > 0))
  const out = await f.call('live', '打开详情', '--allow-screen', '--allow-ui', '--allow-actions')
  assert.equal(out.status, 'pass')
  assert.equal(f.state.taps, 1)
  assert.equal(f.state.releases.length, 1)
  const log = await f.log()
  assert.equal(log.filter(row => row.model).length, 2)
  const plans = log.filter(row => row.history != null)
  assert.deepEqual(plans.map(row => row.history), [0, 1])
  assert.equal(plans[0].pid, plans[1].pid)
  assert.ok(log.find(row => row.proactive).parameters.properties.action)
})

test('主动视频只唤醒检查，预排长按使用新页面唯一目标，无需模型再次决策', streaming, async t => {
  const f = await setup(t, 'condition')
  const state = f.state
  let visible = false
  state.streamUrl = await feed(t, 'mpjpeg', () => Number(state.taps > 0 && !state.operations))
  state.roots = () => state.operations ? [{label:'复制'}] : !state.taps ? [{label:'会话'}]
    : visible ? [{label:'标题'}, {label:'消息'}] : [{label:'加载中'}]
  state.onTap = () => { setTimeout(() => { visible = true }, 1700) }
  const out = await f.call('live','点击「会话」，长按「消息」','--allow-screen','--allow-ui','--allow-actions')
  const {steps} = JSON.parse(await readFile(out.file))
  assert.equal(steps[1].conditional, true)
  assert.equal(steps[1].proactive, true)
  assert.equal(steps[1].ref, 2)
  assert.equal(steps[1].timing.decisionMs, undefined)
  assert.ok(steps[1].timing.ackMs <= steps[1].timing.responseMs)
  assert.equal(state.taps, 1)
  assert.deepEqual(state.operations.map(op => op[0]), ['gesture-custom'])
  assert.deepEqual((await f.log()).filter(row => row.history != null).map(row => row.history), [0, 2])
})

for (const [scenario, reason] of [['quota', 'gemini_rate_limited'], ['no_tool', 'gemini_missing_tool_call'], ['duplicate', 'gemini_invalid_tool_call']]) {
  test('Gemini Live 拒绝异常回复并隐藏服务端详情 ' + scenario, async t => {
    const f = await setup(t, scenario)
    const out = await askExit(f, 3, 'live', goal, '--allow-screen')
    assert.equal(out.reason, reason)
    assert.ok(!JSON.stringify(out).includes('mock-secret'))
    assert.deepEqual(f.state.calls, [])
  })
}

for (const [scenario, reason] of [['disconnect', 'gemini_disconnected'], ['invalid', 'invalid_model_reply']]) {
  test('observe --gemini 在观察失败时结束并释放锁 ' + scenario, streaming, async t => {
    const f = await setup(t, scenario)
    const url = await feed(t, 'mpjpeg', () => 0)
    const out = await observeResult(f, 3, '--stream-url', url, '--gemini', '--allow-screen', '--region', '0,0,0.5,1')
    assert.equal(out.reason, reason)
    assert.equal(JSON.parse(await readFile(out.file)).released, true)
    assert.equal((await f.log()).find(item => item.width).width, 32)
  })
}

test('同一轮预排两步，复用已确认页面并始终重新校验目标', streaming, async t => {
  const f = await setup(t,'pipeline')
  const s = f.state
  s.streamUrl = await feed(t,'mpjpeg',()=>0)
  s.roots = () => [
    {label:'标题'},
    ...['直播间','商品','详情','规格'].slice(s.taps,s.taps+1).map(label=>({label})),
    ...(s.taps === 1 ? [{label:'说明'}] : [])
  ]
  const out = await f.call('live','点击「直播间」，点击「商品」，点击「详情」，确认规格','--allow-screen','--allow-ui','--allow-actions')
  const {steps,uiTree}=JSON.parse(await readFile(out.file))
  assert.deepEqual(steps.map(step=>step.action),['tap','tap','tap','done'])
  assert.equal(steps[0].planned,2)
  assert.ok(steps.slice(1,3).every(step=>step.conditional && step.prefetched && step.ref===2))
  assert.deepEqual((await f.log()).filter(row=>row.history!=null).map(row=>row.history),[0,3])
  assert.equal(s.taps,3)
  assert.equal(uiTree.reads,s.calls.filter(c=>c==='ui-tree').length)
  assert.ok(uiTree.cacheHits>=1 && uiTree.patches>=3 && uiTree.reusedNodes>=3)
  assert.equal(steps.at(-1).plannerSession.previewFrames,0)
})

test('后续条件顺序与用户原文不符时首个点击也不执行',streaming,async t=>{
  const f=await setup(t,'pipeline')
  f.state.streamUrl=await feed(t,'mpjpeg',()=>0)
  f.state.roots=()=>[{label:'标题'},{label:'直播间'}]
  const out=await askExit(f,3,'live','点击「直播间」，点击「详情」，点击「商品」','--allow-screen','--allow-ui','--allow-actions')
  assert.equal(out.reason,'condition_not_authorized')
  assert.equal(f.state.taps,0)
})

test('等待设备回执时仍向同一规划会话推送最新画面',streaming,async t=>{
  const f=await setup(t,'task')
  f.state.streamUrl=await feed(t,'mpjpeg',()=>Number(f.state.taps>0))
  let during
  f.state.onTap=async()=>{
    await new Promise(resolve=>setTimeout(resolve,1500))
    during=await f.log()
  }
  const out=await f.call('live','打开详情','--allow-screen','--allow-ui','--allow-actions')
  const {steps}=JSON.parse(await readFile(out.file))
  assert.equal(during.filter(row=>row.width).length,2)
  assert.equal(during.filter(row=>row.history!=null).length,1)
  assert.equal(steps.at(-1).plannerSession.previewFrames,1)
  assert.equal(f.state.taps,1)
})
