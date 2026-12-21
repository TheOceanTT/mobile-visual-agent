import test from 'node:test'
import assert from 'node:assert/strict'
import { execFile } from 'node:child_process'
import { createServer } from 'node:http'
import { once } from 'node:events'
import { promisify } from 'node:util'
import { setTimeout as wait } from 'node:timers/promises'
import { PNG } from 'pngjs'
import { modelPlanner, runTask } from '../index.mjs'

const app = 'org.example.viewer'
const frame = { x: 0.1, y: 0.2, width: 0.6, height: 0.15 }
const button = { label: '属性', kind: 'button', frame, ref: 'home' }
const version = { label: '系统版本、26.5', kind: 'button', frame, ref: 'value' }
const back = { label: '首页', kind: 'button', identifier: 'BackButton', frame: { ...frame, y: 0 }, ref: 'back' }
const task = '打开属性，读取系统 版本，返回'
function image(value) {
  const png = new PNG({ width: 20, height: 30 })
  png.data.fill(value)
  return PNG.sync.write(png)
}

function fixture() {
  const taps = []
  const driver = {
    async tree() { return { app, nodes: taps.length === 1 ? [back, version] : [button] } },
    async capture() { return image(taps.length) },
    async tap(_, signal, ref) { signal.throwIfAborted(); taps.push(ref) }
  }
  return { driver, taps, report: {} }
}

test('自然语言无需用例文件，能读出合并字段，结果不写入报告', async () => {
  const f = fixture()
  const { report, readings } = await runTask({ app, task, expect: '属性' }, f)
  assert.deepEqual(f.taps, ['home', 'back'])
  assert.deepEqual(readings, [{ label: '系统版本', value: '26.5' }])
  assert.equal(report.status, 'pass')
  assert.ok(!JSON.stringify(report).includes('26.5'))
})

test('未识别的语句在启动和点击前拒绝，禁止歧义和危险操作', async () => {
  const f = fixture()
  f.driver.open = assert.fail
  await assert.rejects(runTask({ app, task: '打开属性，做其他事' }, { ...f, open: true }), /unsupported_local_command/)
  f.driver.tree = async () => ({ app, nodes: [button, button] })
  await assert.rejects(runTask({ app, task }, f), /ambiguous_selector/)
  for (const label of ['删除', '发送', '付款', '提交订单']) {
    f.driver.tree = async () => ({ app, nodes: [{ ...button, label }] })
    f.plan = async () => ({ action: 'tap', ref: 1 })
    await assert.rejects(runTask({ app, task }, f), /forbidden_target/)
  }
  assert.equal(f.taps.length, 0)
})

test('Android TextView 重名时拒绝点击，静态标题、禁用项和危险操作仍受限', async () => {
  const f = fixture()
  const text = { kind: 'android.widget.TextView', role: 'StaticText', frame, label: '详情' }
  f.driver.tree = async () => ({ app, nodes: [text, { ...text, frame: { ...frame, y: 0.5 } }] })
  await assert.rejects(runTask({ app, task: '打开详情' }, f), /ambiguous_selector/)
  for (const fields of [{ heading: true }, { disabled: true }, { hittable: false }, { checked: false },
    { label: '发送' }, { kind: 'XCUIElementTypeStaticText' }]) {
    const node = { ...text, ...fields }
    f.driver.tree = async () => ({ app, nodes: [node] })
    await assert.rejects(runTask({ app, task: '点击' + node.label }, f), /target_not_found/)
  }
  assert.equal(f.taps.length, 0)
})

test('仅接受本轮有效的控件编号，拒绝坐标、额外参数和提前结束', async () => {
  for (const response of [{ action: 'tap', x: 3, y: 4 }, { action: 'tap', ref: 2 },
    { action: 'tap', ref: 1, command: 'unsafe' }, { action: 'done', ref: 1 }]) {
    const f = fixture()
    f.plan = async () => response
    await assert.rejects(runTask({ app, task }, f), /invalid_decision|no_task_progress/)
    assert.equal(f.taps.length, 0)
  }
})

test('推理期间目标变化后复原仍拒绝旧动作', async () => {
  const f = fixture()
  f.plan = async () => { await wait(80); return { action: 'tap', ref: 1 } }
  f.driver.monitor = async (_, receive) => { receive(image(5)); receive(image(0)) }
  await assert.rejects(runTask({ app, task }, f), /stale_target/)
  assert.equal(f.taps.length, 0)
})

test('前台变化、引用过期、停止和未知回执均不重复下发', async () => {
  const f = fixture()
  f.plan = async () => {
    f.driver.tree = async () => ({ app: 'other', nodes: [button] })
    return { action: 'tap', ref: 1 }
  }
  await assert.rejects(runTask({ app, task }, f), /wrong_foreground/)
  const moved = fixture()
  moved.plan = async () => {
    moved.driver.tree = async () => ({ app, nodes: [{ ...button, frame: { ...frame, x: 0.2 } }] })
    return { action: 'tap', ref: 1 }
  }
  await assert.rejects(runTask({ app, task }, moved), /stale_target/)
  assert.equal(moved.taps.length, 0)
  const cancelled = fixture()
  const controller = new AbortController()
  await assert.rejects(runTask({ app, task }, { ...cancelled, signal: controller.signal,
    checkStop: () => controller.abort() }), { name: 'AbortError' })
  assert.equal(cancelled.taps.length, 0)
  const lost = fixture()
  lost.driver.tap = async () => { lost.taps.push(1); throw Error('timeout') }
  await assert.rejects(runTask({ app, task }, lost), /timeout/)
  assert.equal(lost.taps.length, 1)
  assert.equal(lost.report.steps[0].receipt, 'unknown')
})

test('模型服务每次只收到当前控件和历史，独立终态条件能拦截模型误判', async t => {
  const requests = []
  const server = createServer(async (req, res) => {
    let body = ''
    for await (const part of req) body += part
    const content = JSON.parse(body).messages[1].content
    const state = JSON.parse(content[0].text)
    requests.push({ state, count: content.length })
    const action = state.nodes.some(n => n.back) ? { action: 'done', ref: 2 } : { action: 'tap', ref: 1 }
    res.end(JSON.stringify({ choices: [{ message: { content: JSON.stringify(action) } }] }))
  })
  server.listen(0, '127.0.0.1')
  await once(server, 'listening')
  t.after(() => server.close())
  const f = fixture()
  f.plan = modelPlanner({ endpoint: 'http://127.0.0.1:' + server.address().port, model: 'fixture' })
  const { report } = await runTask({ app, task: '找到版本号', expect: '缺失项' }, f)
  assert.equal(report.status, 'fail')
  assert.equal(report.reason, 'expected_result_missing')
  assert.deepEqual(f.taps, ['home'])
  assert.deepEqual(requests.map(r => r.count), [1, 1])
  assert.equal(requests[1].state.history[0].label, '属性')
})

test('模型和宿主必须显式允许传递页面信息，不能和旧用例混用', async () => {
  for (const opts of [['--planner', 'model'], ['--planner', 'host'], ['--case', 'wrong.json']]) {
    await assert.rejects(promisify(execFile)(process.execPath, ['cli.mjs', 'run', '--task', task,
      '--device', 'fixture', '--app', app, ...opts]), e => e.code === 3 &&
      /ui_permission_required|task_requires_run_and_app/.test(e.stdout))
  }
})

test('模型整屏字节只有显式允许时才交给规划器，隐藏密码和输入控件', async () => {
  for (const sendScreen of [false, true]) {
    const f = fixture()
    f.driver.tree = async () => ({ app, nodes: [button, { ...button, label: 'secret', password: true },
      { ...button, label: 'draft', editable: true }] })
    f.plan = async (observation, signal, screenshot) => {
      assert.equal(observation.nodes.length, 1)
      assert.equal(!!screenshot, sendScreen)
      if (screenshot) assert.deepEqual(screenshot, image(0))
      return { action: 'stop' }
    }
    await assert.rejects(runTask({ app, task }, { ...f, sendScreen }), /planner_stopped/)
  }
})
