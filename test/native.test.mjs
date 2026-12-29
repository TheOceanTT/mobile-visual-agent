import test from 'node:test'
import assert from 'node:assert/strict'
import { once } from 'node:events'
import { createServer } from 'node:http'
import { createServer as tcpServer } from 'node:net'
import { readFile } from 'node:fs/promises'
import { app, fixture, askExit } from './support/cli.mjs'
import { roomStream, room, roomFrames } from './support/room.mjs'
import { streaming } from './support/stream.mjs'

const args = ['live','打开商品列表，上滑一次，收起列表','--driver','wda','--provider','compatible',
  '--app',app,'--allow-screen','--allow-actions','--save-visual-case']
const withOCR = {skip: streaming.skip || (process.platform !== 'darwin' && '需要 macOS Vision')}

async function visualRoom(t) {
  const f = await fixture(t)
  const s = f.state
  delete f.env.GEMINI_API_KEY
  f.env.PATH = ''
  s.closed = 0
  s.gestures = []
  s.reply = messages => {
    const input = JSON.parse(messages[1].content[0].text)
    const mark = [4,3,2][input.completed]
    const label = input.captions.find(c => c.mark === mark)?.caption
    return {ticket:input.ticket,...[
      {action:'tap',safe:true,label,mark},
      {action:'swipeUp',safe:true,label,mark,proofMark:3},
      {action:'tap',safe:true,label,mark,proofMark:3},
      {action:'done',proofMark:4}
    ][input.completed]}
  }
  return f
}

async function wda(t) {
  const f = await visualRoom(t)
  const s = f.state
  f.env.MVA_WDA_MJPEG_URL = await roomStream(t,s)
  const server = createServer(async (req,res) => {
    const send = value => res.end(JSON.stringify({value}))
    switch (req.method+' '+req.url) {
      case 'POST /session': return send({sessionId:'abc'})
      case 'DELETE /session/abc': s.closed++; return send(null)
      case 'GET /session/abc/wda/activeAppInfo': return send({bundleId:s.foreground ?? app})
      case 'GET /session/abc/rotation': return send({x:0,y:0,z:s.rotation ?? 0})
      case 'GET /session/abc/window/size': return send({width:160,height:240})
      case 'GET /session/abc/screenshot': return send(room(s.screen ?? s.page).toString('base64'))
      case 'POST /session/abc/actions': {
        let data = ''
        for await (const chunk of req) data += chunk
        const [{actions,parameters}] = JSON.parse(data).actions
        assert.equal(parameters.pointerType,'touch')
        const [move,down,motion,up] = actions
        assert.deepEqual([move.type,down.type,up.type],['pointerMove','pointerDown','pointerUp'])
        s.gestures.push(actions)
        if (s.reject) return res.writeHead(500).end()
        if (!s.frozen) {
          if (motion.type === 'pause') {
            s.tapArgs = {x:move.x/160,y:move.y/240}
            s.onTap()
          } else s.onSwipe({fromX:move.x/160,fromY:move.y/240,toY:motion.y/240})
        }
        return send(null)
      }
      default: assert.fail(req.method+' '+req.url)
    }
  })
  server.listen(0,'127.0.0.1')
  await once(server,'listening')
  t.after(() => server.close())
  f.env.MVA_WDA_URL = 'http://127.0.0.1:'+server.address().port
  return f
}

test('WDA 纯 Rust 探索与无模型回放，回执成功但页面未变化仍失败', withOCR, async t => {
  const f = await wda(t)
  const a = await f.call(...args)
  const replay = ['run','--driver','wda','--visual-case',a.visualCase,'--app',app,'--allow-actions']
  const recorded = JSON.parse(await readFile(a.visualCase))
  assert.equal(recorded.version,2)
  assert.deepEqual(recorded.geometry.input,[160,240])
  delete f.env.VISION_URL
  delete f.env.VISION_MODEL
  const b = await f.call(...replay)
  for (const r of [a,b]) {
    const report = JSON.parse(await readFile(r.file))
    assert.equal(report.status,'pass')
    t.diagnostic(JSON.stringify({provider:report.vision.provider,elapsedMs:report.elapsedMs,
      setupMs:report.vision.setupMs,stepsMs:report.steps.map(s=>s.timing.totalMs)}))
    assert.equal(report.driver,'wda')
    assert.deepEqual(report.vision.geometry,{video:[320,480],input:[160,240],rotation:0})
    assert.equal(report.vision.modelTurns,r===a ? 4 : 0)
    assert.equal(report.uiTree.reads,0)
    assert.ok(report.steps.every(s => s.receipt==='acknowledged' && s.proofSeq>s.beforeSeq && s.proofRegion))
    assert.equal(report.released,true)
  }
  assert.equal(f.state.page,0)
  assert.equal(f.state.miss,undefined)
  assert.equal(f.state.gestures.length,6)
  f.state.frozen = true
  assert.equal((await askExit(f,1,...replay)).reason,'visual_mismatch')
  assert.equal(f.state.gestures.length,7)
  assert.equal(f.state.closed,3)
  assert.equal(f.state.prompts.length,4)
  assert.deepEqual(f.state.calls,[])
})

test('WDA 前台不符或画面串台时，推理和手势均不执行', streaming, async t => {
  const f = await wda(t)
  f.state.foreground = 'org.other'
  assert.equal((await askExit(f,3,...args)).reason,'wrong_foreground')
  f.state.foreground = app
  f.state.screen = 2
  assert.equal((await askExit(f,3,...args)).reason,'wda_video_mismatch')
  assert.equal(f.state.closed,2)
  assert.equal(f.state.prompts.length,0)
  assert.equal(f.state.gestures.length,0)
})

test('WDA 推理后旋转拒发，手势回执失败不重试，均释放会话', withOCR, async t => {
  const f = await wda(t)
  f.state.onModel = () => { f.state.rotation = 180 }
  assert.equal((await askExit(f,3,...args)).reason,'geometry_changed')
  assert.equal(f.state.gestures.length,0)
  f.state.onModel = undefined
  f.state.rotation = undefined
  f.state.reject = true
  assert.equal((await askExit(f,3,...args)).reason,'wda_http_500')
  assert.equal(f.state.gestures.length,1)
  assert.equal(f.state.closed,2)
})

test('原生陪看插话取消旧审批，新任务独立验收，原目标不记通过', withOCR, async t => {
  const { spawn } = await import('node:child_process')
  const { createInterface } = await import('node:readline')
  const { setTimeout: wait } = await import('node:timers/promises')
  const { binary } = await import('../cli.mjs')
  const f = await wda(t)
  const child = spawn(binary,[...args,'--companion'],{env:f.env,timeout:15000})
  const exit = once(child,'close')
  t.after(() => { if (child.exitCode === null) child.kill() })
  let stdout = ''
  child.stdout.on('data',chunk => { stdout += chunk })
  let url
  for await (const line of createInterface({input:child.stderr})) {
    if (line.startsWith('Companion ')) { url = new URL(line.slice(10)); break }
  }
  assert.ok(url,stdout)
  async function command(action,text) {
    const res = await fetch(new URL('/control',url),{
      method:'POST', headers:{Authorization:'Bearer '+url.hash.slice(1)}, body:JSON.stringify({action,text})
    })
    return res.json()
  }
  async function approval() {
    for (let i=0;i<100;i++) {
      const frame = await command('frame')
      if (frame.approval) return frame.approval
      await wait(30)
    }
    assert.fail('missing approval')
  }
  await command('resume')
  const old = await approval()
  assert.equal((await command('say','打开商品并购买')).error,'forbidden_target')
  await command('pause')
  assert.ok((await command('say','打开商品，上滑一次，关闭列表')).ok)
  const fresh = await approval()
  assert.notEqual(old,fresh)
  assert.equal((await command('approve',old)).error,'invalid_approval')
  assert.ok((await command('approve',fresh)).ok)
  for (let i=0;i<2;i++) assert.ok((await command('approve',await approval())).ok)
  const [code] = await exit
  const out = f.track(JSON.parse(stdout))
  assert.equal(code,2,stdout)
  assert.equal(out.reason,'operator_redirect')
  assert.ok(!out.visualCase)
  const report = JSON.parse(await readFile(out.file))
  assert.deepEqual(report.steps.map(s=>s.status),['stopped','pass','pass','pass'])
  assert.equal(report.vision.redirects,1)
  assert.equal(f.state.gestures.length,3)
  assert.equal(f.state.closed,1)
})

async function runner(t) {
  const f = await visualRoom(t)
  const s = f.state
  const images = await roomFrames(s)
  const token = 'synthetic-test-session-token-00001'
  const server = tcpServer(socket => {
    let data = Buffer.alloc(0), timer
    const send = (value,video=false) => {
      const payload = video ? value : Buffer.from(JSON.stringify(value))
      const header = Buffer.alloc(4)
      header.writeUInt32BE(payload.length+(video ? 2**31 : 0))
      socket.write(header.subarray(0,2))
      socket.write(Buffer.concat([header.subarray(2),payload]))
    }
    socket.on('close',()=>clearInterval(timer))
    socket.on('data',chunk => {
      data = Buffer.concat([data,chunk])
      while (data.length>=4 && data.length>=data.readUInt32BE()+4) {
        const boundary = 4+data.readUInt32BE()
        const {operation,token:key,app:id,start,end} = JSON.parse(data.subarray(4,boundary))
        data = data.subarray(boundary)
        if (operation==='open') {
          if (key!==token || id!==app) {
            send({error:'xctest_unauthorized'})
            socket.end()
            return
          }
          send({width:160,height:240,rotation:0})
          timer = setInterval(()=>send(images[s.page],true),40)
          continue
        }
        if (operation==='close') {
          clearInterval(timer)
          s.closed++
        } else if (operation!=='status') {
          s.gestures.push(operation)
          if (s.reject) {
            send({error:'geometry_changed'})
            socket.end()
            return
          }
          if (operation==='tap') {
            s.tapArgs = {x:start[0]/160,y:start[1]/240}
            s.onTap()
          } else if (operation==='swipe') {
            s.onSwipe({fromX:start[0]/160,fromY:start[1]/240,toY:end[1]/240})
          } else assert.fail(operation)
          send(images[s.page],true)
        }
        send({ack:operation})
      }
    })
  })
  server.listen(0,'127.0.0.1')
  await once(server,'listening')
  t.after(()=>server.close())
  f.env.MVA_XCTEST_PORT = String(server.address().port)
  f.env.MVA_XCTEST_TOKEN = token
  return f
}

const runnerArgs = args.map(x=>x==='wda'?'xctest':x)

test('XCTest 同一连接处理交错的 JPEG 和回执，回放不查树也不调用模型', withOCR, async t => {
  const f = await runner(t)
  const a = await f.call(...runnerArgs)
  const replay = ['run','--driver','xctest','--visual-case',a.visualCase,'--app',app,'--allow-actions']
  delete f.env.VISION_URL
  const b = await f.call(...replay)
  for (const run of [a,b]) {
    const data = await readFile(run.file,'utf8')
    assert.ok(!data.includes(f.env.MVA_XCTEST_TOKEN))
    const report = JSON.parse(data)
    assert.equal(report.driver,'xctest')
    assert.equal(report.stream.source,'xctest-jpeg')
    assert.equal(report.uiTree.reads,0)
    assert.equal(report.vision.modelTurns,run===a ? 4 : 0)
    assert.ok(report.steps.every(step=>step.proofSeq>step.beforeSeq))
  }
  assert.deepEqual(f.state.gestures,['tap','swipe','tap','tap','swipe','tap'])
  assert.equal(f.state.closed,2)
  assert.equal(f.state.page,0)
  f.state.reject = true
  assert.equal((await askExit(f,3,...replay)).reason,'geometry_changed')
  assert.equal(f.state.gestures.length,7)
})

test('XCTest 鉴权失败时不取流、不推理、不操作', streaming, async t => {
  const f = await runner(t)
  f.env.MVA_XCTEST_TOKEN = 'bad'.repeat(15)
  assert.equal((await askExit(f,3,...runnerArgs)).reason,'xctest_unauthorized')
  assert.equal(f.state.prompts.length,0)
  assert.deepEqual(f.state.gestures,[])
})
