import test from 'node:test'
import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { once } from 'node:events'
import { readFile } from 'node:fs/promises'
import { createInterface } from 'node:readline'
import { setTimeout as wait } from 'node:timers/promises'
import { PNG } from 'pngjs'
import { binary } from '../cli.mjs'
import { app, fixture } from './support/cli.mjs'
import { feed, streaming, observeReply } from './support/stream.mjs'

async function companion(t, args, setup) {
  const f = await fixture(t)
  f.state.streamUrl = await feed(t, 'mpjpeg', () => Number(f.state.flash || f.state.taps > 0))
  setup?.(f.state)
  const child = spawn(binary, [...args(f), '--device', f.device, '--live', '--companion'], { env:f.env, timeout:15000 })
  t.after(() => { if (child.exitCode === null) child.kill() })
  const exited = once(child, 'close')
  let stdout = ''
  child.stdout.on('data', chunk => { stdout += chunk })
  let url
  const lines = createInterface({ input: child.stderr })
  for await (const line of lines) {
    if (line.startsWith('Companion ')) {
      url = new URL(line.slice(10))
      break
    }
  }
  assert.ok(url, stdout)
  assert.equal(url.hostname, '127.0.0.1')
  const token = url.hash.slice(1)
  const raw = (action, fields, headers) => fetch(new URL('/control', url), {
    method:'POST', headers:{ Authorization:'Bearer '+token, ...headers },
    body: JSON.stringify({action, ...fields})
  })
  async function command(action, fields) {
    const response = await raw(action, fields)
    assert.equal(response.status, 200)
    return response.json()
  }
  async function phase(name) {
    for (let i=0; i<90; i++) {
      const s = await command('frame')
      if (s.phase === name) return s
      await wait(30)
    }
    assert.fail('missing phase '+name)
  }
  async function done(code) {
    const [actual] = await exited
    const result = f.track(JSON.parse(stdout))
    assert.equal(actual, code, stdout)
    const report = JSON.parse(await readFile(result.file))
    assert.equal(report.released, true)
    assert.ok(!JSON.stringify(report).includes(token))
    await assert.rejects(fetch(url))
    return report
  }
  return {url,raw,command,phase,done,state:f.state}
}

test('陪看复用视频流，鉴权、暂停、复核、一次派发和观察均接入真实 CLI', streaming, async t => {
  const c = await companion(t, f => ['run','--case',f.path])
  const html = await (await fetch(c.url)).text()
  assert.match(html,/暂停并接管/)
  assert.doesNotMatch(html, /<!--(STYLE|MARK|SCRIPT)-->/)
  assert.match(html, /id="outlines"/)
  assert.match(html, /class="mark"/)
  assert.ok(!html.includes(c.url.hash.slice(1)))
  assert.equal((await c.raw('resume',{}, { Authorization:'' })).status,403)
  assert.equal((await c.raw('resume',{}, { Origin:'https://example.org' })).status,403)
  const first = await c.command('frame')
  assert.equal(first.paused,true)
  assert.equal(PNG.sync.read(Buffer.from(first.image,'base64')).width,64)
  await c.command('resume')
  const preview = await c.phase('preview')
  assert.equal(preview.action,'tap')
  assert.equal(preview.target.width,0.5)
  await c.command('pause')
  await wait(950)
  assert.equal(c.state.taps,0)
  assert.ok((await c.command('frame')).seq > preview.seq)
  await c.command('resume')
  await c.phase('observing')
  const report = await c.done(0)
  assert.equal(report.steps[0].receipt,'acknowledged')
  assert.equal(c.state.taps,1)
  assert.ok(!c.state.calls.includes('screenshot'))
})

test('从模型推理中插话，取消旧提案并按本地指令执行，原任务不记通过', streaming, async t => {
  const c = await companion(t, () => ['run','--task','打开页面','--planner','model','--app',app,'--allow-ui'],
    state => { state.onModel = () => wait(2500) })
  await c.command('resume')
  await c.phase('planning')
  await c.command('pause')
  assert.ok((await c.command('say',{text:'不支持的命令'})).error)
  assert.equal((await c.command('frame')).paused,true)
  assert.ok((await c.command('say',{text:'确认打开'})).ok)
  const report = await c.done(2)
  assert.equal(report.interventions,1)
  assert.equal(report.reason,'operator_redirect')
  assert.equal(report.steps[0].status,'stopped')
  assert.equal(report.steps[1].action,'assert')
  assert.equal(c.state.taps,0)
})

test('陪看接管后手动改变页面，旧目标不能继续点击', streaming, async t => {
  const c = await companion(t, f => ['run','--case',f.path])
  await c.command('resume')
  await c.phase('preview')
  await c.command('pause')
  c.state.roots = () => [{identifier:'go',label:'别的页面'}]
  await c.command('resume')
  const report = await c.done(3)
  assert.equal(report.reason,'stale_target')
  assert.equal(c.state.taps,0)
})

test('陪看停止时释放设备并关闭视频源', streaming, async t => {
  const c = await companion(t, f => ['run','--case',f.path])
  await c.command('resume')
  await c.phase('preview')
  await c.command('stop')
  assert.equal((await c.done(4)).reason,'stop_requested')
  assert.equal(c.state.taps,0)
})

test('纯观察可追问但不能派发操作，静止画面仍需复核', streaming, async t => {
  const c = await companion(t, () => ['observe','--task','观察','--allow-screen','--seconds','2','--region','0,0.25,1,0.5'],
    state => { state.observe = content => observeReply(content,'normal') })
  assert.equal((await c.command('frame')).interactive,false)
  assert.ok((await c.command('say',{text:'点击打开'})).error)
  await wait(700)
  await c.command('resume')
  assert.equal((await c.phase('observing')).focus.y,0.25)
  await wait(450)
  assert.ok((await c.command('question',{text:'刚才跳动了吗'})).ok)
  const report = await c.done(2)
  assert.equal(report.reason,'no_observed_activity')
  assert.equal(report.replays.length,1)
  assert.match(report.replays[0].answer,/回看/)
  assert.equal(report.durationMs,2000)
  assert.equal(c.state.taps,0)
})

test('接管期间的视觉变化即便恢复也标记拦截，新指令只执行一次', streaming, async t => {
  const c = await companion(t, f => ['run','--case',f.path])
  await c.command('resume')
  assert.equal((await c.phase('preview')).changed,false)
  await c.command('pause')
  c.state.flash = true
  await wait(200)
  c.state.flash = false
  await wait(200)
  assert.equal((await c.command('frame')).changed,true)
  assert.ok((await c.command('say',{text:'点击打开，确认已打开'})).ok)
  const report = await c.done(2)
  assert.equal(report.reason,'operator_redirect')
  assert.equal(c.state.taps,1)
  assert.equal(report.steps[0].status,'stopped')
  assert.equal(report.steps[1].receipt,'acknowledged')
})
