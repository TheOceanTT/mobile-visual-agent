import test from 'node:test'
import assert from 'node:assert/strict'
import {readFile,writeFile} from 'node:fs/promises'
import {dirname,join} from 'node:path'
import {app,fixture,askExit,iphone} from './support/cli.mjs'
import {streaming} from './support/stream.mjs'
import {roomStream} from './support/room.mjs'
import {focusedWindow} from '../src/driver/window.mjs'

const withOCR={skip:streaming.skip || (process.platform !== 'darwin' && '需要 macOS Vision')}
const goal='打开商品列表，上滑一次，确认新的商品出现，收起列表'
const args=['live',goal,'--vision-only','--app',app,'--allow-screen','--allow-actions']
async function setup(t,scenario='visual'){
  const f=await fixture(t)
  delete f.env.VISION_URL
  delete f.env.VISION_MODEL
  Object.assign(f.env,{GEMINI_API_KEY:'mock-secret',GEMINI_TEST_CASE:scenario,GEMINI_TEST_LOG:f.path+'.log',
    NODE_OPTIONS:'--import='+new URL('./support/gemini.mjs',import.meta.url).href})
  f.state.streamUrl=await roomStream(t,f.state)
  return f
}

test('纯视觉首次探索和离线回归。真实视频解码、坐标命中、独立结果、无任何读树',withOCR,async t=>{
  const f=await setup(t)
  const a=await f.call(...args,'--save-visual-case')
  assert.equal(a.status,'pass')
  const log=await readFile(f.env.GEMINI_TEST_LOG,'utf8')
  assert.equal(log.split('\n').filter(l=>l.includes('"fields"')).length,4)
  assert.ok(!log.includes('nodes'))
  delete f.env.GEMINI_API_KEY
  delete f.env.NODE_OPTIONS
  const b=await f.call('run','--live','--app',app,'--allow-actions','--vision-only','--visual-case',a.visualCase)
  for(const r of [a,b]){
    const report=JSON.parse(await readFile(r.file))
    assert.equal(report.uiTree.reads,0)
    assert.equal(report.released,true)
    assert.equal(report.vision.modelTurns,r===a?4:0)
    assert.deepEqual(report.steps.map(s=>s.action),['tap','swipe','tap'])
    assert.ok(report.steps.every(s=>s.proofSeq && s.receipt==='acknowledged'))
  }
  assert.equal(f.state.miss,undefined)
  assert.equal(f.state.page,0)
  assert.equal(f.state.taps,4)
  assert.ok(!f.state.calls.some(x=>['ui-tree','describe','keyboard'].includes(x)))
  const local=['run','--live','--app',app,'--allow-actions','--vision-only','--visual-case',a.visualCase]
  f.state.foreground='org.example.other'
  assert.equal((await askExit(f,3,...local)).reason,'wrong_foreground')
  f.state.foreground=app
  const invalid=JSON.parse(await readFile(a.visualCase))
  invalid.steps.at(-1).proof.png='bad!'
  await writeFile(a.visualCase,JSON.stringify(invalid))
  assert.equal((await askExit(f,3,...local)).reason,'invalid_visual_case')
  assert.equal(f.state.taps,4)
  assert.equal(await readFile(f.env.GEMINI_TEST_LOG,'utf8'),log)
})
for(const [scenario,reason,code,taps] of [['wrongTicket','wrong_visual_turn',3,0],['risk','forbidden_target',3,0],['staleProof','visual_no_change',2,1],['earlyDone','visual_incomplete',2,1],['opposite','visual_incomplete',2,1]]){
  test('纯视觉拒绝 '+scenario+' / '+reason,taps?withOCR:streaming,async t=>{
    const f=await setup(t,scenario)
    const out=await askExit(f,code,...args)
    assert.equal(out.reason,reason)
    assert.equal(f.state.taps,taps)
    assert.equal(out.visualCase,undefined)
  })
}
test('纯视觉不走 iPhone describe，不接受缺少权限的回放',async t=>{
  const f=await iphone(t)
  assert.equal((await askExit(f,3,'run','--vision-only','--visual-case',f.path,'--app',app,'--live')).reason,'action_permission_required')
  const out=await askExit(f,3,'run','--vision-only','--visual-case',f.path,'--app',app,'--live','--allow-actions','--device',f.device)
  assert.equal(out.reason,'visual_foreground_unsupported')
  assert.ok(!f.state.calls.some(x=>['ui-tree','describe','launch-app'].includes(x)))
})
test('Android 窗口校验拒绝遮挡、窗口身份缺失和多显示器歧义',()=>{
  const window='mCurrentFocus=Window{abc u0 org.example/.Home}\nmFocusedApp=ActivityRecord{cc u0 org.example/.Home t1}\n'
  assert.equal(focusedWindow(window).bundleId,'org.example')
  for(const x of ['',window+window,window.replace('org.example','system.alert')])assert.throws(()=>focusedWindow(x),/foreground_unknown/)
})

test('Android 纯视觉只走窗口管理器，前台不符时不取流也不触发手势', async t => {
  const f = await fixture(t)
  f.state.devices = [{ udid: f.device, kind: 'device', platform: 'android', state: 'device' }]
  const dir = dirname(f.path)
  await writeFile(join(dir, 'adb'), `#!/bin/sh
[ "$*" = "-s ${f.device} shell dumpsys window displays" ] || exit 1
echo 'mCurrentFocus=Window{abc u0 org.other/.Home}'
echo 'mFocusedApp=ActivityRecord{cc u0 org.other/.Home t1}'
`, {mode: 0o700})
  f.env.PATH = dir + ':' + f.env.PATH
  await writeFile(f.path, JSON.stringify({version:1, app, platform:'android', viewport:[320,480],
    steps:[{gesture:'tap',target:{rect:{x:0,y:0,width:0.2,height:0.2},png:''},proof:{rect:{x:0,y:0,width:0.2,height:0.2},png:''}}]}))
  const result = await askExit(f, 3, 'run', '--live', '--device', f.device, '--app', app, '--allow-actions',
    '--vision-only', '--visual-case', f.path)
  assert.equal(result.reason, 'wrong_foreground')
  assert.ok(!f.state.calls.some(x => ['foreground-app','ui-tree','describe','gesture-tap'].includes(x)))
})
