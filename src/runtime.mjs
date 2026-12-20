import { setTimeout as wait } from 'node:timers/promises'
import { PNG } from 'pngjs'
import { match, target } from './scenario.mjs'
import { sampleScreens, watchTransition } from './frames.mjs'
import { crop, fingerprint } from './pixels.mjs'
import { readClip } from './recording.mjs'
import { rules } from './model.mjs'

const maxGapMs = 250

export async function readNodes(ctx) {
  ctx.signal.throwIfAborted()
  const tree = await ctx.driver.tree(ctx.signal)
  ctx.signal.throwIfAborted()
  if (tree.app !== ctx.app) throw Error('wrong_foreground')
  if (tree.alert) throw Error('alert_present')
  if (tree.truncated) throw Error('truncated_tree')
  return tree.nodes
}

async function expect(ctx, selectors) {
  const until = performance.now() + 8000
  do {
    const nodes = await readNodes(ctx)
    if (selectors.every(s => match(nodes, s))) return true
    await wait(100, null, { signal: ctx.signal })
  } while (performance.now() < until)
  return false
}

async function observe(ctx, selector) {
  const png = PNG.sync.read(await ctx.driver.capture(ctx.signal))
  const node = target(await readNodes(ctx), selector)
  const patch = crop(png, node.frame)
  return { patch, node, hash: fingerprint(patch) }
}

function verify(initial, current) {
  const a = initial.node
  const b = current.node
  if (initial.hash !== current.hash || a.identifier !== b.identifier || a.label !== b.label ||
      a.kind !== b.kind || !!a.selected !== !!b.selected ||
      ['x', 'y', 'width', 'height'].some(k => a.frame[k] !== b.frame[k])) throw Error('stale_target')
}

async function confirm(ctx, spec, step, initial) {
  if (ctx.decide === rules) return
  const cancel = new AbortController()
  const signal = AbortSignal.any([ctx.signal, cancel.signal, AbortSignal.timeout(10000)])
  let done = false
  const instruction = spec.instruction ?? JSON.stringify(spec.tap)
  const proposal = ctx.decide(instruction, initial.patch, signal)
    .then(choice => ({ choice }), error => ({ error })).finally(() => { done = true })
  try {
    while (!done) {
      signal.throwIfAborted()
      if (ctx.driver.monitor) {
        await ctx.driver.monitor(signal, bytes => {
          const current = crop(PNG.sync.read(bytes), initial.node.frame)
          step.monitored++
          if (fingerprint(current) !== initial.hash) throw Error('stale_target')
        })
      } else {
        verify(initial, await observe(ctx, spec.tap))
        step.monitored++
      }
      await Promise.race([proposal, wait(30, null, { signal })])
    }
    signal.throwIfAborted()
    const result = await proposal
    if (result.error) throw result.error
    if (result.choice !== 'tap') throw Error('proposal_refused')
  } finally {
    cancel.abort()
  }
}

async function execute(ctx, spec, step) {
  const { driver, signal, keepPatch } = ctx
  const nodes = await readNodes(ctx)
  target(nodes, spec.tap)
  const initial = await observe(ctx, spec.tap)
  step.before = initial.hash
  await confirm(ctx, spec, step, initial)
  const record = ctx.video && spec.watch
  if (record) await driver.start(signal)
  try {
    const current = await observe(ctx, spec.tap)
    verify(initial, current)
    const { frame, ref } = current.node
    const watch = spec.watch ? watchTransition(current.patch, frame, step, keepPatch) : null
    ctx.checkStop?.()
    signal.throwIfAborted()
    step.receipt = 'unknown'
    const tapSignal = AbortSignal.any([signal, AbortSignal.timeout(8000)])
    if (watch && driver.tapAndCapture) {
      step.source = 'runner-batch'
      await driver.tapAndCapture(ref, tapSignal, watch.receive)
    } else {
      await driver.tap(frame, tapSignal, ref)
    }
    step.receipt = 'acknowledged'
    if (watch && !driver.tapAndCapture) {
      step.source = 'screenshots'
      await sampleScreens(driver, signal, watch.receive)
    }
    if (!await expect(ctx, spec.expect)) return 'fail'
    if (watch) {
      const png = PNG.sync.read(await driver.capture(signal))
      const finalNodes = await readNodes(ctx)
      if (!spec.expect.every(s => match(finalNodes, s))) return 'fail'
      const after = crop(png, frame)
      step.after = fingerprint(after)
      step.process = watch.finish(after, maxGapMs)
      if (keepPatch) {
        await keepPatch(step.index + '-before.png', PNG.sync.write(current.patch))
        await keepPatch(step.index + '-after.png', PNG.sync.write(after))
      }
    }
  } finally {
    if (record) {
      const clip = await driver.stop(AbortSignal.timeout(30000))
      step.video = await readClip(clip, initial.node.frame, signal, maxGapMs)
    }
  }
  if (step.video?.status === 'fail' || step.process?.status === 'fail') return 'fail'
  if (step.video?.status === 'review' && step.video.reason !== 'sampling_gap') return 'review'
  return step.process?.status ?? 'pass'
}

export async function executeScenario(scenario, { driver, decide = rules, report = {}, signal = AbortSignal.timeout(120000),
  keepPatch, video = false, checkStop } = {}) {
  const ctx = { driver, decide, signal, keepPatch, video, checkStop, app: scenario.app }
  report.steps = []
  report.scenario = scenario.name
  let verdict = 'pass'
  for (const [index, spec] of scenario.steps.entries()) {
    const step = { index: index + 1, action: spec.tap ? 'tap' : 'assert', status: 'running', monitored: 0 }
    report.steps.push(step)
    try {
      step.status = spec.tap ? await execute(ctx, spec, step) :
        await expect(ctx, spec.expect) ? 'pass' : 'fail'
    } catch (error) {
      step.status = signal.aborted ? 'stopped' : 'error'
      throw error
    }
    if (step.status === 'fail') {
      step.reason = step.process?.reason ?? step.video?.reason ?? 'expectation_failed'
      verdict = 'fail'
      break
    }
    if (step.status === 'review') verdict = 'review'
  }
  report.status = verdict
  return report
}
