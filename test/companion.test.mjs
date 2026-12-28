import test from 'node:test'
import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { once } from 'node:events'
import { readFile, writeFile } from 'node:fs/promises'
import { createInterface } from 'node:readline'
import { setTimeout as wait } from 'node:timers/promises'
import { PNG } from 'pngjs'
import { binary } from '../cli.mjs'
import { app, fixture, iphone, captureHelper } from './support/cli.mjs'
import { feed, streaming, observeReply } from './support/stream.mjs'

async function companion(t, args, setup, device = fixture) {
  const f = await device(t)
  f.state.streamUrl ??= await feed(t, 'mpjpeg', () => f.state.quiet ? undefined : Number(f.state.flash || f.state.taps > 0))
  await setup?.(f.state, f)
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

test('最后一步等待断言时接受插话，执行新指令并记录干预', streaming, async t => {
  let ready = false, reads = 0
  const c = await companion(t, f => ['run','--case',f.path], async (state, f) => {
    await writeFile(f.path, JSON.stringify({version:1,app,name:'last',
      steps:[{tap:{id:'go'},expect:[{label:'Ready'}]}]}))
    state.roots = () => {
      if (state.taps) reads++
      return [{identifier:'go',label:state.taps ? ready ? 'Ready' : 'Loading' : '打开'}]
    }
  })
  await c.command('resume')
  for (let i=0; i<150 && reads<2; i++) await wait(20)
  assert.ok(reads>=2)
  await c.command('pause')
  assert.ok((await c.command('say',{text:'确认go'})).ok)
  ready = true
  const report = await c.done(2)
  assert.equal(report.reason,'operator_redirect')
  assert.equal(report.interventions,1)
  assert.equal(report.steps.find(s => s.action==='assert')?.status,'pass')
  assert.equal(c.state.taps,1)
})

test('iPhone 按变化出帧，静止后追问无需等待下一帧', streaming, async t => {
  let closed
  const c = await companion(t, () => ['observe','--task','观察','--allow-screen','--seconds','3'],
    async (state, f) => {
      closed = await captureHelper(f, {event:'ready',device:"Test's iPhone",port:Number(new URL(state.streamUrl).port)})
      state.observe = content => observeReply(content,'normal')
    }, iphone)
  await c.command('resume')
  await c.phase('observing')
  await wait(400)
  c.state.flash = true
  await wait(400)
  c.state.quiet = true
  await wait(300)
  const last = await c.command('frame')
  assert.ok((await c.command('question',{text:'刚才跳动了吗'})).ok)
  let answer
  for (let i=0; i<30 && !answer; i++) {
    await wait(30)
    answer = (await c.command('frame')).answer
  }
  assert.match(answer,/回看/)
  const report = await c.done(2)
  assert.equal(report.stream.onChange,true)
  assert.equal(report.stream.frames,last.seq)
  assert.equal(report.replays.length,1)
  assert.equal(report.replays[0].frames.at(-1),last.seq)
  assert.match(report.replays[0].answer,/回看/)
  await closed()
})

test('静止设备只有一帧时明确告知无法回看，不向模型发送重复帧', streaming, async t => {
  let closed
  const c = await companion(t, () => ['observe','--task','观察','--allow-screen','--seconds','2'],
    async (state, f) => {
      closed = await captureHelper(f, {event:'ready',device:"Test's iPhone",port:Number(new URL(state.streamUrl).port)})
    }, iphone)
  c.state.quiet = true
  await wait(250)
  await c.command('resume')
  await c.phase('observing')
  assert.ok((await c.command('question',{text:'刚才的画面发生了什么变化'})).ok)
  const report = await c.done(2)
  assert.equal(report.replays[0].reason,'insufficient_frames')
  assert.match(report.replays[0].answer,/画面不足/)
  assert.equal(c.state.prompts.length,0)
  await closed()
})

test('陪看通过鉴权长连接推送首帧、连续帧与暂停状态，断开不终止任务', streaming, async t => {
  const c = await companion(t, () => ['run','--app',app,'--task','点击打开'])
  const endpoint = new URL('/stream',c.url)
  assert.equal((await fetch(endpoint,{method:'POST'})).status,403)
  const stream = await fetch(endpoint,{method:'POST',headers:{Authorization:'Bearer '+c.url.hash.slice(1)}})
  assert.match(stream.headers.get('content-type'),/ndjson/)
  const reader = stream.body.pipeThrough(new TextDecoderStream()).getReader()
  let buffer = ''
  async function next() {
    while (!buffer.includes('\n')) {
      const result = await reader.read()
      assert.equal(result.done,false)
      buffer += result.value
    }
    const i = buffer.indexOf('\n')
    const data = JSON.parse(buffer.slice(0,i))
    buffer = buffer.slice(i+1)
    return data
  }
  const first = await next()
  assert.equal(first.paused,true)
  assert.equal(PNG.sync.read(Buffer.from(first.image,'base64')).width,64)
  let frame = await next()
  assert.ok(frame.seq > first.seq && frame.image)
  await c.command('resume')
  while(frame.phase!=='preview') frame = await next()
  await c.command('pause')
  while(!frame.paused) frame = await next()
  assert.equal(c.state.taps,0)
  await reader.cancel()
  await c.command('stop')
  await c.done(4)
})

test('本地任务临时插话保留已确认步骤，等待明确继续且不重复派发', streaming, async t => {
  const c = await companion(t, () => ['run','--app',app,'--task','点击打开，确认已打开','--expect','已打开'])
  await c.command('resume')
  await c.phase('observing')
  assert.ok((await c.command('temporary',{text:'确认已打开'})).ok)
  assert.equal((await c.phase('suspended')).paused,true)
  assert.equal(c.state.taps,1)
  await c.command('resume')
  const report=await c.done(0)
  assert.equal(report.completedTemporary,1)
  assert.equal(c.state.taps,1)
  assert.equal(report.steps.filter(s=>s.action==='assert').length,2)
  assert.equal(c.state.prompts.length,0)
})

test('模型临时任务独立规划，迟到的旧点击作废，主任务从新画面继续', streaming, async t => {
  let main = 0
  const c = await companion(t, () => ['run','--task','查看直播间','--planner','model','--app',app,'--allow-ui'],
    state => {
      state.reply = async messages=>{
        const { task, history } = JSON.parse(messages[1].content[0].text)
        if(task==='查看直播间' && ++main===1){
          await wait(800)
          return {action:'tap',ref:1}
        }
        return {action:history.length?'done':'assert',ref:1}
      }
    })
  await c.command('resume')
  await c.phase('planning')
  for(let i=0; i<60 && !main; i++)await wait(20)
  assert.equal(main,1)
  assert.ok((await c.command('watch')).error)
  assert.ok((await c.command('question',{text:'回看'})).error)
  assert.ok((await c.command('temporary',{text:'先看看有没有入口'})).ok)
  assert.equal((await c.phase('suspended')).paused,true)
  const temporary = JSON.parse(c.state.prompts[1][1].content[0].text)
  assert.equal(temporary.suspendedTask.goal,'查看直播间')
  await wait(850)
  assert.equal(c.state.taps,0)
  await c.command('resume')
  const report=await c.done(0)
  assert.equal(report.interventions,1)
  assert.equal(report.completedTemporary,1)
  assert.equal(c.state.taps,0)
  assert.equal(main,3)
  assert.ok(!JSON.stringify(report).includes('先看看有没有入口'))
})

test('操作中开启异常送检并回看，暂停期间采集继续且模型无动作权限', streaming, async t => {
  const c = await companion(t, () => ['run','--task','查看直播间','--planner','model','--app',app,'--allow-ui','--allow-screen'],
    state => {
      state.reply = async messages=>{
        const content=messages[1].content
        if(JSON.parse(content[0].text).window)return observeReply(content,'flicker')
        await wait(1400)
        return {action:'tap',ref:1}
      }
    })
  await c.command('resume')
  await c.phase('planning')
  await c.command('pause')
  assert.ok((await c.command('watch')).ok)
  await wait(150)
  c.state.flash=true
  await wait(180)
  c.state.flash=false
  for(let i=0; i<60 && !(await c.command('frame')).event; i++)await wait(30)
  assert.equal((await c.command('frame')).event.finding,'flicker')
  assert.ok((await c.command('question',{text:'画面是否闪回'})).ok)
  for(let i=0; i<60 && !(await c.command('frame')).answer; i++)await wait(30)
  assert.match((await c.command('frame')).answer,/回看/)
  assert.equal(c.state.taps,0)
  await c.command('stop')
  await c.done(4)
})

test('主任务收尾等待送检，晚到的闪回结论写入报告并标记复核', streaming, async t => {
  let release
  const ready = new Promise(resolve => { release=resolve })
  const c=await companion(t, () => ['run','--task','检查直播间','--planner','model','--app',app,'--allow-ui','--allow-screen'],
    state => {
      state.reply=async messages=>{
        const content=messages[1].content
        const context=JSON.parse(content[0].text)
        if(context.window){
          release()
          await wait(800)
          return observeReply(content,'flicker')
        }
        if(!context.history.length)await ready
        return {action:context.history.length?'done':'assert',ref:1}
      }
    })
  await c.command('resume')
  await c.phase('planning')
  assert.ok((await c.command('watch')).ok)
  await wait(160)
  c.state.flash=true
  await wait(170)
  c.state.flash=false
  const report=await c.done(2)
  assert.equal(report.reason,'session_visual_review')
  assert.equal(report.sessionWindows[0].result.finding,'flicker')
  assert.equal(c.state.taps,0)
})

test('等待条件时接受插话，作废未派发动作', streaming, async t => {
  const c = await companion(t, () => ['run','--task','等待「详情」出现后点击','--app',app])
  await c.command('resume')
  await c.phase('locating')
  await wait(250)
  assert.ok((await c.command('say',{text:'确认打开'})).ok)
  const report = await c.done(2)
  assert.equal(report.reason,'operator_redirect')
  assert.equal(report.steps[0].conditional,true)
  assert.equal(c.state.taps,0)
})

test('陪看返回动作走快速复核，仍只执行一次',streaming,async t=>{
  const c=await companion(t,f=>['run','--case',f.path],s=>{
    s.roots=()=>[{identifier:'go',label:s.taps?'已打开':'返回'}]
  })
  await c.command('resume')
  const report=await c.done(0)
  assert.equal(report.steps[0].gate,'fast')
  assert.equal(c.state.taps,1)
})

test('风险动作等待当前批准，拒绝过期批准和暂停中的提交',streaming,async t=>{
  const c=await companion(t,f=>['run','--case',f.path],s=>{
    s.roots=()=>[{identifier:'go',label:s.taps?'已打开':'发送'}]
  })
  await c.command('resume')
  const {approval}=await c.phase('approval')
  assert.ok(approval)
  assert.equal((await c.command('approve',{text:'stale'})).error,'invalid_approval')
  await c.command('pause')
  assert.equal((await c.command('approve',{text:approval})).error,'invalid_approval')
  await wait(840)
  assert.equal(c.state.taps,0)
  await c.command('resume')
  assert.ok((await c.command('approve',{text:approval})).ok)
  const report=await c.done(0)
  assert.equal(report.steps[0].gate,'approval')
  assert.ok(!JSON.stringify(report).includes(approval))
  assert.equal(c.state.taps,1)
})

test('回执期间接管再继续，原计划作废并保留已经完成的点击',streaming,async t=>{
  let finishTap
  const held=new Promise(resolve=>{finishTap=resolve})
  const c=await companion(t,()=>['run','--app',app,'--task','点击「直播间」，点击「商品」，点击「详情」','--planner','model','--allow-ui'],state=>{
    state.roots=()=>[{label:state.taps?'商品':'直播间'}]
    state.onTap=()=>held
    state.reply=()=>state.taps?{action:'done',ref:1}:{
      action:'tap',ref:1,then:['商品','详情'].map(label=>({label,action:'tap',timeoutMs:3000}))
    }
  })
  await c.command('resume')
  await c.phase('sent')
  await c.command('pause')
  finishTap()
  await c.phase('observing')
  await c.command('resume')
  const report=await c.done(0)
  assert.equal(c.state.taps,1)
  assert.equal(report.steps[0].planned,2)
  assert.deepEqual(report.steps.map(s=>s.action),['tap','done'])
  assert.equal(c.state.prompts.length,2)
})

test('视觉探索逐步批准，结束时由陪看者决定是否保存裁片', {
  skip: streaming.skip || (process.platform !== 'darwin' && '需要 macOS Vision')
}, async t => {
  const { roomStream } = await import('./support/room.mjs')
  const c = await companion(t, () => ['live','打开商品，上滑一次，收起列表','--vision-only','--app',app,
    '--allow-screen','--allow-actions'], async (state, f) => {
    delete f.env.VISION_URL
    delete f.env.VISION_MODEL
    Object.assign(f.env, { GEMINI_API_KEY:'mock-secret', GEMINI_TEST_CASE:'visual', GEMINI_TEST_LOG:f.path+'.log',
      NODE_OPTIONS:'--import='+new URL('./support/gemini.mjs',import.meta.url).href })
  }, async t => {
    const f = await fixture(t)
    f.state.streamUrl = await roomStream(t, f.state)
    return f
  })
  assert.ok((await c.phase('ready')).vision)
  await c.command('resume')
  for (const action of ['tap','swipe','tap']) {
    const s = await c.phase('approval')
    assert.equal(s.action, action)
    assert.ok(s.target && s.approval)
    assert.ok((await c.command('approve', { text:s.approval })).ok)
  }
  await c.phase('saveCase')
  assert.ok((await c.command('saveCase')).ok)
  const report = await c.done(0)
  assert.equal(report.visualCaseSaved,true)
  assert.equal(report.uiTree.reads,0)
  assert.equal(c.state.taps,2)
})
