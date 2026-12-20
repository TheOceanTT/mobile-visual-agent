import { createHash, randomUUID } from 'node:crypto'
import { existsSync, readFileSync, writeFileSync, mkdirSync, renameSync, rmSync } from 'node:fs'
import { spawn } from 'node:child_process'
import { parseArgs } from 'node:util'
import { join, isAbsolute } from 'node:path'
import { fileURLToPath } from 'node:url'
import { argent, panel } from './src/drivers.mjs'
import { executeScenario } from './src/runtime.mjs'
import { validateScenario } from './src/scenario.mjs'
import { runTask } from './src/task.mjs'
import { hostPlanner } from './src/planner.mjs'
import { rules, vision, modelPlanner } from './src/model.mjs'

process.umask(0o077)
const root = fileURLToPath(new URL('./.runs/', import.meta.url))
const exits = { pass: 0, fail: 1, review: 2, error: 3, stopped: 4 }
const hash = text => createHash('sha256').update(text).digest('hex')
const print = data => console.log(JSON.stringify(data))

function save(dir, report) {
  const path = join(dir, 'report.json')
  writeFileSync(path + '.tmp', JSON.stringify(report, null, 2))
  renameSync(path + '.tmp', path)
}

function reason(error) {
  if (/^[a-z][a-z0-9_-]{1,80}$/.test(error.message)) return error.message
  if (/^[A-Z_0-9]+$/.test(error.code)) return error.code
  return error.name
}

async function run(opts, dir, report) {
  const cancel = new AbortController()
  const stop = () => cancel.abort(Error('stop_requested'))
  const signal = AbortSignal.any([cancel.signal, AbortSignal.timeout(120000)])
  const lock = join(root, hash(opts.device) + '.lock')
  const marker = join(dir, 'stop')
  const poll = () => { if (existsSync(marker)) stop() }
  process.once('SIGINT', stop)
  process.once('SIGTERM', stop)
  let held = false
  let readings, host
  let lastProgress
  const timer = setInterval(() => {
    poll()
    const progress = [report.status, report.steps.length, report.steps.at(-1)?.live?.length, report.steps.at(-1)?.status].join('/')
    if (progress !== lastProgress) save(dir, report)
    lastProgress = progress
  }, 100)
  try {
    poll()
    signal.throwIfAborted()
    writeFileSync(lock, report.id, { flag: 'wx' })
    held = true
    report.status = 'running'
    process.env.ARGENT_SESSION = report.id
    process.env.ARGENT_ARTIFACTS_DIR = join(dir, 'artifacts')
    const driver = opts.panel ? panel(opts.panel, dir, opts.device) : argent(opts.device)
    report.capabilities = await driver.probe(signal)
    if (opts.mode === 'probe') {
      report.status = 'pass'
    } else if (opts.mode === 'task') {
      if (!report.capabilities.automation) throw Error('unsupported_device')
      report.planner = opts.planner
      if (opts.planner === 'host') host = hostPlanner()
      const plan = opts.planner === 'model' ? modelPlanner({
        endpoint: process.env.VISION_URL, model: process.env.VISION_MODEL, token: process.env.VISION_TOKEN
      }) : host?.plan
      const result = await runTask(opts, {
        driver, report, signal, plan, checkStop: poll, open: opts.open, sendScreen: opts['allow-screen']
      })
      readings = result.readings
    } else if (opts.mode === 'inspect') {
      const tree = await driver.tree(signal)
      if (tree.app !== opts.app) throw Error('wrong_foreground')
      if (tree.alert || tree.truncated) throw Error('incomplete_view')
      const selectors = tree.nodes.filter(n => n.identifier || (opts.labels && n.label)).map(n => ({
        id: n.identifier, kind: n.kind, label: opts.labels ? n.label : undefined, selected: n.selected
      }))
      print({ selectors })
      report.status = 'pass'
    } else if (opts.mode === 'replay') {
      report.replay = await driver.replay(opts.file, signal)
      report.status = report.replay.ok ? 'pass' : 'fail'
    } else {
      if (!report.capabilities.automation) throw Error('unsupported_device')
      const decide = opts.mode === 'agent' ? vision({
        endpoint: process.env.VISION_URL, model: process.env.VISION_MODEL, token: process.env.VISION_TOKEN
      }) : rules
      const keepPatch = opts.evidence ? (name, bytes) => writeFileSync(join(dir, name), bytes) : undefined
      await executeScenario(opts.scenario, { driver, report, signal, decide, keepPatch, video: opts.video, checkStop: poll })
    }
    signal.throwIfAborted()
  } catch (error) {
    report.status = cancel.signal.aborted ? 'stopped' : 'error'
    report.reason = !held && error.code === 'EEXIST' ? 'device_busy' : reason(signal.reason ?? error)
  } finally {
    host?.close()
    clearInterval(timer)
    process.off('SIGINT', stop)
    process.off('SIGTERM', stop)
    rmSync(join(dir, 'current.png'), { force: true })
    if (held) {
      rmSync(lock)
      report.released = true
    }
    report.finished = new Date().toISOString()
    save(dir, report)
  }
  print({ id: report.id, status: report.status, reason: report.reason, readings, file: join(dir, 'report.json') })
  process.exitCode = exits[report.status]
}

async function main() {
  const string = { type: 'string' }
  const bool = { type: 'boolean' }
  const { values: opts, positionals: [command, id, extra] } = parseArgs({
    allowPositionals: true,
    options: { device: string, panel: string, case: string, app: string, labels: bool, mode: { ...string, default: 'hybrid' },
      task: string, planner: string, expect: string, open: bool, 'allow-ui': bool, 'allow-screen': bool,
      video: bool, evidence: bool, file: string, 'allow-crops': bool }
  })
  if (extra || !['run', 'submit', 'status', 'stop', 'validate'].includes(command)) throw Error('invalid_command')
  if (command === 'status' || command === 'stop') {
    if (!/^[a-f0-9-]{36}$/.test(id)) throw Error('invalid_id')
    const dir = join(root, id)
    const report = JSON.parse(readFileSync(join(dir, 'report.json')))
    if (command === 'stop' && !report.finished) {
      writeFileSync(join(dir, 'stop'), '')
      return print({ id, stopRequested: true })
    }
    return print(report)
  }
  if (opts.task !== undefined) {
    if (command !== 'run' || !opts.app || opts.mode !== 'hybrid' || opts.case || opts.labels || opts.file ||
        opts.video || opts.evidence || opts['allow-crops']) throw Error('task_requires_run_and_app')
    opts.mode = 'task'
    opts.planner ??= 'local'
    if (!['local', 'host', 'model'].includes(opts.planner)) throw Error('invalid_planner')
    if (opts.planner !== 'local' && !opts['allow-ui']) throw Error('ui_permission_required')
    if (opts.planner !== 'model' && opts['allow-screen']) throw Error('screen_requires_model')
  } else if (opts.mode === 'task' || opts.planner || opts.open || opts.expect || opts['allow-ui'] || opts['allow-screen']) {
    throw Error('task_required')
  }
  if (command === 'validate' || ['hybrid', 'agent'].includes(opts.mode)) {
    if (!opts.case) throw Error('case_required')
    opts.scenario = validateScenario(JSON.parse(readFileSync(opts.case, 'utf8')))
    if (command === 'validate') return print({ valid: true, steps: opts.scenario.steps.length })
  } else if (opts.case) throw Error('case_not_used_by_mode')
  if (process.argv[2] !== command || id || !opts.device ||
      !['hybrid', 'agent', 'probe', 'inspect', 'replay', 'task'].includes(opts.mode)) throw Error('invalid_run')
  if (opts.mode === 'inspect' && (command !== 'run' || !opts.app)) throw Error('inspect_requires_app')
  if (!['inspect', 'task'].includes(opts.mode) && (opts.app || opts.labels)) throw Error('app_is_defined_in_case')
  if (opts.panel && !isAbsolute(opts.panel)) throw Error('bound_panel_path_required')
  if (opts.mode === 'replay' && (!opts.file || opts.panel)) throw Error('argent_recording_required')
  if (opts.mode === 'agent' && !opts['allow-crops']) throw Error('crop_permission_required')
  const runId = process.env.MOBILE_AGENT_CHILD_ID ?? randomUUID()
  if (!/^[a-f0-9-]{36}$/.test(runId)) throw Error('invalid_id')
  const dir = join(root, runId)
  const report = { id: runId, status: 'queued', mode: opts.mode, driver: opts.panel ? 'panel' : 'argent',
    deviceHash: hash(opts.device), started: new Date().toISOString(), steps: [], released: false }
  if (!process.env.MOBILE_AGENT_CHILD_ID) {
    mkdirSync(root, { recursive: true })
    mkdirSync(dir)
    save(dir, report)
  }
  if (command === 'submit') {
    const child = spawn(process.execPath, [process.argv[1], 'run', ...process.argv.slice(3)], {
      detached: true, stdio: 'ignore', env: { ...process.env, MOBILE_AGENT_CHILD_ID: runId }
    })
    child.unref()
    return print({ id: runId, status: 'queued' })
  }
  await run(opts, dir, report)
}

main().catch(error => {
  print({ status: 'error', reason: reason(error) })
  process.exitCode = 3
})
