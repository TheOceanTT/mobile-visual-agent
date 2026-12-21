import test from 'node:test'
import assert from 'node:assert/strict'
import { setTimeout as wait } from 'node:timers/promises'
import { PNG } from 'pngjs'
import { runScenario, runTask, validateScenario } from '../index.mjs'

const app = 'org.example.reader'
const frame = { x: 0, y: 0, width: 1, height: 0.5 }
const button = { x: 0, y: 0.75, width: 0.5, height: 0.25 }
const moved = { x: 0.25, y: 0.25, width: 0.5, height: 0.25 }
const scenario = (...steps) => ({ version: 1, name: 'Reader', app, steps })
const expect = [{ label: '还原' }]
const step = { tap: { label: '切换' }, watch: { target: { id: 'body' } }, expect }
function page(mode) {
  let taps = 0, count = 0
  const rect = () => taps === 1 && (mode === 'moves' || mode === 'lateMove' && count >= 5) ? moved : frame
  const driver = {
    async tree() {
      return { app, nodes: [
        { identifier: 'body', label: taps === 1 ? '新正文' : '正文', kind: 'StaticText', frame: rect() },
        { label: taps === 1 ? '还原' : '切换', kind: 'button', frame: button }
      ] }
    },
    async tap(target) { assert.deepEqual(target, button); taps++; count = 0 },
    async capture() {
      const img = new PNG({ width: 32, height: 32 })
      img.data.fill(5)
      function fill(r, value) {
        for (let i = 32 * r.y; i < 32 * (r.y + r.height); i++) {
          img.data.fill(value, (32 * i + r.x * 32) * 4, (32 * i + (r.x + r.width) * 32) * 4)
        }
      }
      count++
      fill(button, taps ? 180 : 120)
      const revert = mode === 'revert' && count === 5
      fill(rect(), mode === 'white' && taps && count === 5 ? 255 : taps === 1 && mode !== 'unchanged' && !revert ? 150 : 20)
      return PNG.sync.write(img)
    }
  }
  return { driver, report: {}, taps: () => taps }
}

test('选择器限定容器，按控件树顺序对包含匹配取第 2 条，重名不隐式取首条', async () => {
  const f = page()
  const row = (y, id) => ({ label: '示例·详情', frame: { ...button, height: 0.125, y }, ref: id })
  const nodes = [{ identifier: 'card', frame }, row(0.75, 'other'), row(0, 'one'), row(0.25, 'two')]
  let chosen
  f.driver.tree = async () => ({ app, nodes })
  f.driver.tap = async (_, signal, ref) => { chosen = ref }
  const target = { contains: '详情', within: { id: 'card' } }
  const run = tap => runScenario(scenario({ tap, expect: [{ id: 'card' }] }), f)
  await assert.rejects(run(target), /ambiguous_selector/)
  await assert.rejects(run({ ...target, nth: 3 }), /target_unavailable/)
  assert.equal(chosen, undefined)
  await run({ ...target, nth: 2 })
  assert.equal(chosen, 'two')
})

test('无效动作、方向、空包含、序号和观察规则在执行前拒绝', () => {
  for (const shape of [{ ...step, longPress: { id: 'a' } }, { swipe: { target: { id: 'a' }, direction: 'x' } },
    { tap: { contains: '' } }, { tap: { label: 'ok', nth: 0 } }, { ...step, watch: { target: {} } },
    { type: { target: { id: 'entry' }, text: 'submit\n' } }]) {
    assert.throws(() => validateScenario(scenario({ ...shape, expect })))
  }
})

test('只有按钮刷新，控件树正文虽变但像素不变，固定用例失败', async () => {
  const f = page('unchanged')
  const result = await runScenario(scenario(step), f)
  assert.equal(result.status, 'fail')
  assert.equal(result.steps[0].reason, 'content_unchanged')
  assert.equal(f.taps(), 1)
})

test('模型指定独立正文，捕获一次短暂回退且不能被后续 done 覆盖', async () => {
  const f = page('revert')
  f.plan = async () => ({ action: 'tap', ref: 2, watch: { ref: 1, expect: 'changed' } })
  const { report } = await runTask({ app, task: '检查切换后正文是否闪回' }, f)
  assert.equal(report.status, 'fail')
  assert.equal(report.reason, 'visual_reverted')
  assert.equal(f.taps(), 1)
})

test('本地自然语言检查正文文字、动态换框与首次基线恢复', async () => {
  const f = page('moves')
  const task = '点击切换，观察body变为「新正文」，点击还原，观察body恢复'
  const { report } = await runTask({ app, task }, f)
  assert.equal(report.status, 'pass', JSON.stringify(report.reason))
  assert.deepEqual(report.steps[0].watchAfter, moved)
  assert.deepEqual(report.steps[1].watchAfter, frame)
  assert.equal(report.steps[0].before, report.steps[1].after)
  assert.equal(f.taps(), 2)
})

test('输入仅允许用户原话指定的普通聚焦输入框，不泄露草稿或重发', async () => {
  const f = page()
  const input = { kind: 'TextField', identifier: 'query', editable: true, focused: true, value: 'private', frame }
  f.driver.tree = async () => ({ app, nodes: [input] })
  const operations = []
  f.driver.perform = async op => operations.push(op)
  f.plan = async ({ nodes }) => {
    assert.ok(!JSON.stringify(nodes).includes('private'))
    return { action: 'type', ref: 1, text: 'invented' }
  }
  const task = '在query输入「draft」'
  await assert.rejects(runTask({ app, task }, f), /input_not_authorized/)
  delete f.plan
  input.focused = false
  await assert.rejects(runTask({ app, task }, f), /input_not_focused/)
  input.focused = true
  const { report } = await runTask({ app, task }, f)
  assert.deepEqual(operations, [{ action: 'type', text: 'draft' }])
  assert.ok(!JSON.stringify(report).includes('draft'))
  f.driver.perform = async () => { operations.push('timeout'); throw Error('timeout') }
  await assert.rejects(runTask({ app, task }, f), /timeout/)
  assert.equal(operations.length, 2)
})

test('正文出现白闪或目标文本不符，独立观察分别判定失败', async () => {
  for (const [mode, text, reason] of [['white', '新正文', 'white_flash'], ['moves', '其他正文', 'watch_text_mismatch']]) {
    const f = page(mode)
    const result = await runScenario(scenario({ ...step, watch: { ...step.watch, text } }), f)
    assert.equal(result.status, 'fail')
    assert.equal(result.steps[0].reason, reason)
  }
})

test('找不到观察目标、观察目标重名或缺少恢复基线时均不触发动作', async () => {
  const f = page()
  await assert.rejects(runScenario(scenario({ ...step, watch: { target: { id: 'missing' } } }), f), /watch_target_missing/)
  await assert.rejects(runScenario(scenario({ ...step, watch: { ...step.watch, expect: 'restored' } }), f), /missing_watch_baseline/)
  const tree = f.driver.tree
  f.driver.tree = async () => {
    const snapshot = await tree()
    snapshot.nodes.push(snapshot.nodes[0])
    return snapshot
  }
  await assert.rejects(runScenario(scenario(step), f), /ambiguous_selector/)
  assert.equal(f.taps(), 0)
})

test('固定用例支持四种动作，输入框失焦后拒绝输入', async () => {
  const f = page()
  const field = { identifier: 'entry', kind: 'TextField', editable: true, focused: true, frame }
  f.driver.tree = async () => ({ app, nodes: [field, { identifier: 'feed', frame }] })
  const operations = []
  f.driver.perform = async op => operations.push(op)
  const target = { id: 'feed' }
  const steps = [{ longPress: target }, { swipe: { target, direction: 'up' } },
    { scroll: { target, direction: 'right' } }, { type: { target: { id: 'entry' }, text: 'Draft' } }]
    .map(action => ({ ...action, expect: [target] }))
  await runScenario(scenario(...steps), f)
  assert.deepEqual(operations.map(o => o.action), ['longPress', 'swipe', 'scroll', 'type'])
  field.focused = false
  await assert.rejects(runScenario(scenario(steps[3]), f), /input_not_focused/)
  assert.equal(operations.length, 4)
})

test('多步截图等布局与像素都稳定后才长按，使用最终位置', async () => {
  const f = page()
  const tree = f.driver.tree
  const capture = f.driver.capture
  let shots = 0
  f.driver.tree = async () => {
    const view = await tree()
    if (shots >= 2) view.nodes[0].frame = moved
    return view
  }
  f.driver.capture = async () => {
    const bytes = await capture()
    if (f.taps() && ++shots <= 3) {
      const img = PNG.sync.read(bytes)
      img.data.fill(30 * shots)
      return PNG.sync.write(img)
    }
    return bytes
  }
  const presses = []
  f.driver.perform = async (op, rect) => presses.push([op.action, rect, shots])
  const result = await runScenario(scenario({ tap: step.tap, expect }, { longPress: { id: 'body' }, expect }), f)
  assert.equal(result.status, 'pass')
  assert.deepEqual(presses, [['longPress', moved, 6]])
})

test('多步截图持续变化或更换目标身份时不派发第二步', async () => {
  for (const mode of ['moving', 'replacement']) {
    const f = page()
    const tree = f.driver.tree
    let reads = 0
    f.driver.tree = async () => {
      const view = await tree()
      if (f.taps() && ++reads >= 3) {
        if (mode === 'moving') view.nodes[0].frame = reads % 2 ? moved : frame
        else view.nodes[0].label = '另一条消息'
      }
      return view
    }
    let presses = 0
    f.driver.perform = async () => { presses++ }
    await assert.rejects(runScenario(scenario({ tap: step.tap, expect }, { longPress: { id: 'body' }, expect }), f), /stale_target/)
    assert.equal(presses, 0)
    assert.equal(f.taps(), 1)
  }
})

test('正文框稳定时慢读树不阻塞逐帧截图，恢复基线仍可验证', async t => {
  const f = page('moves')
  const tree = f.driver.tree
  const capture = f.driver.capture
  let reads = 0, shots = 0
  f.driver.tree = async () => {
    if (f.taps()) {
      reads++
      await wait(165)
    }
    return tree()
  }
  f.driver.capture = async () => {
    shots++
    await wait(105)
    return capture()
  }
  const restore = { tap: { label: '还原' }, watch: { target: { id: 'body' }, expect: 'restored' }, expect: [{ label: '切换' }] }
  const result = await runScenario(scenario(step, restore), f)
  assert.equal(result.status, 'pass', result.reason)
  assert.equal(result.steps[0].before, result.steps[1].after)
  assert.ok(reads < shots / 2)
  for (const s of result.steps) assert.ok(s.process.largestGap <= 250)
  t.diagnostic(JSON.stringify({ reads, shots, gaps: result.steps.map(s => s.process.largestGap) }))
})

test('截图自身过慢仍保留 sampling_gap', async () => {
  const f = page()
  const capture = f.driver.capture
  f.driver.capture = async () => {
    if (f.taps()) await wait(290)
    return capture()
  }
  const result = await runScenario(scenario(step), f)
  assert.equal(result.status, 'review')
  assert.equal(result.steps[0].process.reason, 'sampling_gap')
})

test('正文在第 5 张截图时移位，按新框重裁该帧并继续观察', async () => {
  const f = page('lateMove')
  const result = await runScenario(scenario(step), f)
  assert.equal(result.status, 'pass', result.reason)
  const [observed] = result.steps
  assert.deepEqual(observed.watchAfter, moved)
  assert.ok(observed.live.length > 5)
  assert.equal(new Set(observed.live.map(item => item.hash)).size, 1)
})

test('第二步锁定基线后目标再次移动，仍拒绝长按', async () => {
  const f = page()
  const tree = f.driver.tree
  const capture = f.driver.capture
  let shots = 0, presses = 0
  f.driver.capture = async () => {
    if (f.taps()) shots++
    return capture()
  }
  f.driver.tree = async () => {
    const view = await tree()
    if (shots >= 3) view.nodes[0].frame = moved
    return view
  }
  f.driver.perform = async () => { presses++ }
  await assert.rejects(runScenario(scenario({ tap: step.tap, expect }, { longPress: { id: 'body' }, expect }), f), /stale_target/)
  assert.equal(presses, 0)
})
