import test from 'node:test'
import assert from 'node:assert/strict'
import { setTimeout as wait } from 'node:timers/promises'
import { readFile } from 'node:fs/promises'
import { PNG } from 'pngjs'
import { runScenario, validateScenario } from '../index.mjs'
import { assessClip } from '../src/recording.mjs'

const app = 'org.example.sandbox'
const frame = { x: 0.1, y: 0.2, width: 0.5, height: 0.3 }
const plan = { version: 1, app, name: 'Open', steps: [
  { tap: { id: 'go' }, expect: [{ label: 'Ready' }] }
] }

function image(value) {
  const png = new PNG({ width: 100, height: 100 })
  png.data.fill(value)
  return PNG.sync.write(png)
}

function fixture() {
  const taps = []
  const driver = {
    async tree() {
      return { app, nodes: taps.length ? [{ label: 'Ready' }] : [{ identifier: 'go', frame }] }
    },
    async capture() { return image(taps.length ? 255 : 0) },
    async tap(rect) { taps.push(rect) }
  }
  return { driver, report: {}, taps }
}

test('随附的独立用例都能通过相同的入口校验', async () => {
  for (const file of ['files.ios', 'settings.ios']) {
    const scenario = JSON.parse(await readFile(new URL('../examples/' + file + '.json', import.meta.url)))
    assert.equal(validateScenario(scenario).steps.length, 3)
  }
})

test('拒绝未知动作、空选择器和无断言的步骤', () => {
  for (const spec of [{ swipe: true, expect: [{ label: 'A' }] }, { tap: {}, expect: [] },
    { tap: { id: 'a' } }, { expect: [{ kind: 'button' }] }, { expect: [{ label: 'a', checked: 1 }] }]) {
    assert.throws(() => validateScenario({ ...plan, steps: [spec] }))
  }
})

test('新应用只需更换包名和选择器，不要求固定步骤数或页面名称', async () => {
  const f = fixture()
  const second = 'org.example.readonly'
  f.driver.tree = async () => ({ app: second, nodes: [{ kind: 'Tab', label: 'Blue', selected: true }] })
  const report = await runScenario({ version: 1, name: 'Theme', app: second, steps: [
    { expect: [{ label: 'Blue', kind: 'tab', selected: true }] }
  ] }, f)
  assert.equal(report.status, 'pass')
  assert.equal(f.taps.length, 0)
})

test('目标唯一时仅派发一次，按用例声明检查终态', async () => {
  const f = fixture()
  const report = await runScenario(plan, f)
  assert.deepEqual(f.taps, [frame])
  assert.equal(report.steps[0].receipt, 'acknowledged')
  assert.equal(report.status, 'pass')
})

test('错误前台、弹窗、截断、歧义和不可点击的目标均不执行', async () => {
  const node = { identifier: 'go', frame }
  for (const change of [{ app: 'wrong' }, { alert: true }, { truncated: true }, { nodes: [node, node] },
    { nodes: [{ ...node, disabled: true }] }, { nodes: [{ ...node, frame: { ...frame, x: 1 } }] }]) {
    const f = fixture()
    f.driver.tree = async () => ({ app, nodes: [node], ...change })
    await assert.rejects(runScenario(plan, f), /foreground|alert|truncated|ambiguous|unavailable|bounds/)
    assert.equal(f.taps.length, 0)
  }
})

test('重新读取时控件移动，即使像素相同也不得点击', async () => {
  const f = fixture()
  let calls = 0
  f.driver.tree = async () => ({ app, nodes: [{ identifier: 'go', frame: {
    ...frame, x: ++calls >= 3 ? 0.2 : 0.1
  } }] })
  await assert.rejects(runScenario(plan, f), /stale_target/)
  assert.equal(f.taps.length, 0)
})

test('等待模型期间捕获短暂变化，取消建议', async () => {
  const f = fixture()
  f.decide = async (_, patch, signal) => {
    await wait(500, null, { signal })
    return 'tap'
  }
  f.driver.monitor = async (_, receive) => { receive(image(0)); receive(image(255)) }
  await assert.rejects(runScenario(plan, f), /stale_target/)
  assert.equal(f.report.steps[0].monitored, 2)
  assert.equal(f.taps.length, 0)
})

test('模型拒绝或提供未授权操作时，不发出动作', async () => {
  for (const choice of ['stop', 'tap 55 77']) {
    const f = fixture()
    f.decide = async () => choice
    await assert.rejects(runScenario(plan, f), /proposal_refused/)
    assert.equal(f.taps.length, 0)
  }
})

test('最后复核后仍响应停止，未知回执不重发', async () => {
  const f = fixture()
  const controller = new AbortController()
  await assert.rejects(runScenario(plan, { ...f, signal: controller.signal, checkStop: () => controller.abort() }),
    { name: 'AbortError' })
  assert.equal(f.taps.length, 0)
  f.driver.tap = async () => { f.taps.push(1); throw Error('timeout') }
  await assert.rejects(runScenario(plan, f), /timeout/)
  assert.equal(f.report.steps[0].receipt, 'unknown')
  assert.equal(f.taps.length, 1)
})

test('录像检测短时回退和空档', () => {
  const frames = Array.from({ length: 26 }, (_, i) => ({ pts: i * 100, pixels: Buffer.alloc(24, i ? 255 : 0) }))
  assert.equal(assessClip(frames, 250).status, 'pass')
  assert.equal(assessClip(frames.filter(f => f.pts < 300 || f.pts > 800), 250).reason, 'sampling_gap')
  frames[9].pixels.fill(0)
  assert.equal(assessClip(frames, 250).firstDifference, 900)
})

test('不依赖面板的通用驱动连续截图路径完成真实两秒窗口', async () => {
  const f = fixture()
  const report = await runScenario({ ...plan, steps: [{ ...plan.steps[0], watch: true }] }, f)
  assert.equal(report.status, 'pass')
  assert.equal(report.steps[0].process.windowMs, 2000)
  assert.ok(report.steps[0].process.samples.length >= 8)
})
