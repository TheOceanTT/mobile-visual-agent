import { PNG } from 'pngjs'
import { setTimeout as wait } from 'node:timers/promises'
import { crop, fingerprint } from './pixels.mjs'
import { readNodes } from './runtime.mjs'
import { field, localPlanner } from './planner.mjs'

const sensitive = /密码|验证码|口令|密钥|助记词|passcode|password|secret|one.time.code/i
const risky = /删除|抹掉|重置|移除|付款|购买|支付|订阅|发送|发布|提交|安装|授予|允许|退出登录|注销|确认订单|呼叫|转账|共享|分享|delete|erase|reset|remove|purchase|pay|subscribe|send|post|submit|install|allow|sign.?out|transfer|share|call/i
const normalize = value => String(value ?? '').trim()
const same = (a,b) => JSON.stringify(a) === JSON.stringify(b)

function candidates(nodes) {
  const list = []
  for (const node of nodes) {
    const { frame, kind, role } = node
    const label = normalize(node.label)
    const id = normalize(node.identifier)
    const text = label + ' ' + id
    if ((!label && !id) || node.hidden || node.covered || node.editable || node.password ||
        sensitive.test(text) || !frame || /keyboard|text.?field|secure|application/i.test(kind)) continue
    const { x, y, width, height } = frame
    if (![x, y, width, height].every(Number.isFinite) || x < 0 || y < 0 || width <= 0 || height <= 0 ||
        x + width > 1.001 || y + height > 1.001) continue
    const back = /^(BackButton|back|返回|上一级)$/i.test(id) || /^(返回|Back|上一级)$/i.test(label)
    const button = /button|^tab$|^menuitem$/i.test(kind) || /^(button|tab|menuitem)$/i.test(role)
    const tappable = !!(button || back) && !node.disabled && node.hittable !== false && node.checked === undefined &&
      !/switch|toggle|checkbox/i.test(kind + ' ' + role) && !risky.test(text)
    const item = { ref: list.length + 1, label, id, kind, selected: !!node.selected,
      hasValue: !!normalize(node.value), back, tappable }
    list.push({ item, node })
  }
  return list
}

const surface = list => list.map(({ item }) => item)
const patchHash = (image, entry) => fingerprint(crop(image, entry.node.frame))

async function observe(ctx) {
  const before = candidates(await readNodes(ctx))
  const bytes = await ctx.driver.capture(ctx.signal)
  const list = candidates(await readNodes(ctx))
  if (!same(surface(before), surface(list))) throw Error('unstable_page')
  if (!list.length) throw Error('no_visible_nodes')
  return { list, bytes, image: PNG.sync.read(bytes) }
}

function decision(input, list) {
  if (!input || typeof input !== 'object' || Array.isArray(input)) throw Error('invalid_decision')
  const { action, ref } = input
  if (['stop', 'wait'].includes(action) && Object.keys(input).length === 1) return { action }
  if (!['tap', 'read', 'done', 'assert'].includes(action) || Object.keys(input).length !== 2 ||
      !Number.isInteger(ref) || ref < 1 || ref > list.length) throw Error('invalid_decision')
  if (action === 'tap' && !list[ref - 1].item.tappable) throw Error('forbidden_target')
  return { action, ref }
}

// 模型返回前还不知道它会选哪个控件。逐帧保留变化过的候选编号，避免目标复原后被误点。
async function choose(ctx, snapshot, history, step) {
  const { list, image, bytes } = snapshot
  const input = { task: ctx.task, nodes: surface(list), history }
  const signal = AbortSignal.any([ctx.signal, AbortSignal.timeout(45000)])
  const pending = Promise.resolve(ctx.plan(input, signal, ctx.sendScreen ? bytes : undefined))
    .then(value => ({ value }), error => ({ error }))
  const changed = new Set()
  const hashes = new Map()
  function inspect(bytes) {
    signal.throwIfAborted()
    const frame = PNG.sync.read(bytes)
    step.monitored++
    for (const entry of list) {
      const { tappable, ref } = entry.item
      if (!tappable || changed.has(ref)) continue
      if (!hashes.has(ref)) hashes.set(ref, patchHash(image, entry))
      if (patchHash(frame, entry) !== hashes.get(ref)) changed.add(ref)
    }
  }
  let result
  while (!(result = await Promise.race([pending, wait(60, null, { signal })]))) {
    if (ctx.driver.monitor) await ctx.driver.monitor(signal, inspect)
    else inspect(await ctx.driver.capture(signal))
  }
  signal.throwIfAborted()
  if (result.error) throw result.error
  const next = decision(result.value, list)
  if (next.action === 'tap' && changed.has(next.ref)) throw Error('stale_target')
  return next
}

async function freshTarget(ctx, snapshot, ref) {
  const entry = snapshot.list[ref - 1]
  const current = await observe(ctx)
  const fresh = current.list[ref - 1]
  if (!same(surface(snapshot.list), surface(current.list)) || !same(entry.node.frame, fresh.node.frame) ||
      normalize(entry.node.value) !== normalize(fresh.node.value) ||
      patchHash(snapshot.image, entry) !== patchHash(current.image, fresh)) throw Error('stale_target')
  return fresh.node
}

async function click(ctx, snapshot, ref, step) {
  const node = await freshTarget(ctx, snapshot, ref)
  ctx.checkStop?.()
  ctx.signal.throwIfAborted()
  step.receipt = 'unknown'
  await ctx.driver.tap(node.frame, AbortSignal.any([ctx.signal, AbortSignal.timeout(8000)]), node.ref)
  step.receipt = 'acknowledged'
  const before = surface(snapshot.list)
  const deadline = performance.now() + 5000
  do {
    await wait(200, null, { signal: ctx.signal })
    const after = surface(candidates(await readNodes(ctx)))
    if (after.length && !same(before, after)) {
      await wait(300, null, { signal: ctx.signal })
      if (same(after, surface(candidates(await readNodes(ctx))))) return
    }
  } while (performance.now() < deadline)
  throw Error('change_unconfirmed')
}

export async function runTask({ app, task, expect }, { driver, plan, sendScreen = false, open = false,
  signal = AbortSignal.timeout(120000), report = {}, checkStop } = {}) {
  if (typeof app !== 'string' || !/^[a-zA-Z0-9_][a-zA-Z0-9._-]+$/.test(app) ||
      typeof task !== 'string' || !task.trim() || (expect !== undefined && !normalize(expect))) throw Error('invalid_task')
  const ctx = { app, task, driver, signal, plan: plan ?? localPlanner(task), sendScreen, checkStop }
  const history = []
  const readings = []
  report.steps = []
  report.status = 'running'
  if (open) {
    checkStop?.()
    signal.throwIfAborted()
    await driver.open(app, signal)
  }
  while (history.length < 16) {
    const step = { index: history.length + 1, status: 'running', monitored: 0 }
    report.steps.push(step)
    try {
      const snapshot = await observe(ctx)
      const { action, ref } = await choose(ctx, snapshot, history, step)
      step.action = action
      step.ref = ref
      checkStop?.()
      signal.throwIfAborted()
      if (action === 'stop') throw Error('planner_stopped')
      const item = snapshot.list[ref - 1]?.item
      if (action === 'done') {
        if (!history.some(h => h.action !== 'wait')) throw Error('no_task_progress')
        await freshTarget(ctx, snapshot, ref)
        const ok = !expect || snapshot.list.some(e => e.item.label === expect || e.item.id === expect)
        step.status = report.status = ok ? 'pass' : 'fail'
        if (!ok) report.reason = 'expected_result_missing'
        return { report, readings }
      }
      if (action === 'wait') await wait(400, null, { signal })
      else if (action === 'tap') await click(ctx, snapshot, ref, step)
      else {
        const node = await freshTarget(ctx, snapshot, ref)
        if (action === 'read') {
          const row = field(item.label)
          const value = normalize(node.value) || row.value || item.label
          if (!value) throw Error('no_readable_value')
          readings.push({ label: row.label || item.id, value })
        }
      }
      history.push({ action, label: item?.label, id: item?.id })
      step.status = 'pass'
    } catch (error) {
      step.status = report.status = signal.aborted ? 'stopped' : 'error'
      throw error
    }
  }
  report.status = 'error'
  throw Error('step_limit')
}
