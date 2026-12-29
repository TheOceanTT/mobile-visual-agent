const $ = id => document.getElementById(id)
const key = location.hash.slice(1)
const phases = {saveCase:"确认保存",approval:'等待单次批准',finished:'正在整理报告',suspended:'临时任务完成',ready:'等待开始', locating:'定位控件', settling:'等待布局稳定', planning:'模型决策', preview:'动作预告', checking:'复核目标', sent:'等待设备回执', observing:'检查结果'}
const actions = {tap:'点击', longPress:'长按', scroll:'滚动', swipe:'滑动', type:'输入文字', observe:'持续观察', read:'读取', assert:'断言', done:'核对终态'}
let state, mode, busy = false, ended = false, decoding = false, latest
const findings = {normal:'正常', idle:'画面静止', uncertain:'需复核', flicker:'闪烁', stall:'停顿', detached:'脱离底部', jump:'跳动', other:'其他异常'}
async function request(action, data = {}) {
  const r = await fetch('/control', {method:'POST', headers:{'Content-Type':'application/json', Authorization:'Bearer '+key},
    body:JSON.stringify({action,...data}), signal:AbortSignal.timeout(4000)})
  if(!r.ok) throw Error(String(r.status))
  return r.json()
}
function box(id, rect) {
  const el=$(id)
  el.hidden=!rect
  if(rect) for(const [prop,k] of [['left','x'],['top','y'],['width','width'],['height','height']]) el.style[prop]=rect[k]*100+'%'
}
function display(s) {
  state=s
  const sent=s.phase==='sent', ready=s.phase==='ready'
  $('net').textContent='本机已连接'
  $('net').classList.add('pass')
  $('gate').dataset.tone=s.changed?'blocked':s.paused?'hold':'active'
  $('keys').hidden=!s.interactive
  $('counter').textContent='FRAME  '+String(s.seq).padStart(5,'0')
  box('target',s.target)
  box('focus',s.focus)
  $('phase').textContent=phases[s.phase]||s.phase
  $('gate').textContent=sent?'已派发':s.paused?'门禁关闭':s.pending?'切换中':s.phase==='checking'?'复核中':s.interactive?'自动运行':'观察中'
  $('title').textContent=s.paused?(ready?'准备就绪':'已接管'):(actions[s.action]||phases[s.phase])
  $('detail').textContent=sent?'已派发的动作无法撤回，接管将阻止后续动作。':s.pending?'新指令将在安全节点执行。':s.paused?(ready?'确认设备画面后开始。':'可直接操作手机，继续时会重新核对目标。'):s.interactive?'接管可拦住下一次派发，视频会保持连接。':'连续观察期间可随时结束任务。'
  $('target').dataset.blocked=String(!!s.changed)
  $('approve').hidden=!s.approval||s.paused||s.pending
  $('approve').disabled=busy||!!s.changed
  if(s.approval&&!s.paused){
    $('gate').textContent='等待批准'
    $('detail').textContent='请先核对框内目标。批准只对当前动作有效，执行前还会复核画面。'
  }
  if(s.changed){
    $('gate').textContent='拦截 · 画面已变'
    $('detail').textContent='目标区域发生过变化。旧动作不会派发，可插话改用新指令。'
  }
  if(s.vision&&s.paused&&!ready) $('detail').textContent='已接管。原有视觉计划失效，不会继续派发。'
  if(s.vision&&s.changed) $('detail').textContent='目标区域发生过变化，请停止并重新开始。'
  if(sent&&s.paused)$('title').textContent='已拦住后续动作'
  $('toggle').hidden=s.phase==='finished'||!s.interactive&&!ready
  $('toggle').dataset.playing=String(!s.paused)
  const suspended=s.phase==='suspended'
  if(suspended) {
    $('title').textContent='临时任务完成'
    $('detail').textContent=(s.readings?s.readings+'。':'')+'原任务已保留，继续时会重新定位。'
  } else if(s.temporary) $('phase').textContent='临时任务 · '+$('phase').textContent
  $('toggleLabel').textContent=s.paused?(ready?'开始运行':suspended?'继续原任务':'继续运行'):'暂停并接管'
  $('stop').disabled=false
  $('toggle').disabled=busy||s.answering
  const save=s.phase==='saveCase'
  $('saveCase').hidden=$('discardCase').hidden=!save||s.paused
  if(save) $('detail').textContent='用例包含目标和结果区域的图片。请确认这些内容可以保存在本地。'
  $('composer').hidden=s.vision&&!s.replaceVisual||s.phase==='finished'||!s.interactive&&!s.replay
  $('modes').hidden=!s.session
  $('monitor').hidden=s.phase==='finished'||!s.session||!s.replay
  $('watch').textContent=s.monitoring?'关闭异常送检':'开启异常送检'
  $('watch').setAttribute('aria-pressed',String(s.monitoring))
  $('event').textContent=s.event&&s.monitoring?(s.event.ms/1000).toFixed(1)+' s · '+findings[s.event.finding]:
    s.monitoring?'正在监测闪回、跳动和停顿恢复':'开启后，异常前后的整屏选帧会发给模型。'
  if(!s.session)mode=s.replay?'question':'say'
  else if(!mode||mode==='temporary'&&s.temporary)mode=s.temporary?(s.replay?'question':'say'):'temporary'
  compose()
}
function compose(){
  const s=state
  for(const button of document.querySelectorAll('[data-mode]')){
    const name=button.dataset.mode
    button.hidden=name==='question'&&!s.replay||name==='temporary'&&s.temporary
    button.setAttribute('aria-pressed',String(name===mode))
  }
  const question=mode==='question', temp=mode==='temporary'
  document.querySelector('label').textContent=s.session?'会话指令':question?'追问 · 最近 5 秒':'插话接管'
  $('text').placeholder=question?'刚才画面是否闪回？':temp&&s.model?'先检查一下当前页面的播放状态':'例如，点击设置，确认通用'
  $('sendLabel').textContent=question?'请模型回看':temp?'执行临时任务':'替换后续步骤'
  $('hint').textContent=question?(s.answering?'正在回看…':s.answer||'发送问题和最近 5 秒的抽样画面给模型。'):
    temp?(s.model?'使用当前模型。':'使用本地中文指令。')+'完成后暂停，等待你继续原任务。':'执行本地中文指令，放弃原计划，结果标为需复核。'
  if(s.replaceVisual){
    $('text').placeholder='例如，打开商品列表，上滑一次'
    $('hint').textContent='换目标后从当前画面重新规划。原任务标记为需复核，不保存回归用例。'
  }
  $('send').disabled=busy||s.pending||s.answering||!$('text').value.trim()
}
for(const button of document.querySelectorAll('[data-mode]'))button.onclick=()=>{
  mode=button.dataset.mode
  compose()
  $('text').focus()
}
$('watch').onclick=()=>command(state.monitoring?'unwatch':'watch')
async function renderImage(data){
  latest=data
  if(decoding)return
  decoding=true
  try {
    while(latest&&!ended){
      const img=new Image()
      img.src='data:image/png;base64,'+latest
      latest=null
      await img.decode()
      if(ended)break
      $('phone').src=img.src
      $('screen').hidden=false
      $('empty').hidden=true
    }
  } catch { $('notice').textContent='预览解码失败，请检查画面。' }
  finally {decoding=false}
}
async function stream(){
  try {
    const r=await fetch('/stream',{method:'POST', headers:{Authorization:'Bearer '+key}})
    if(!r.ok)throw Error(String(r.status))
    const reader=r.body.pipeThrough(new TextDecoderStream()).getReader()
    let rest=''
    for(;;){
      const {value,done}=await reader.read()
      if(done)throw Error('closed')
      const lines=(rest+value).split('\n')
      rest=lines.pop()
      for(const line of lines){
        const s=JSON.parse(line)
        if(!state?.session&&s.session)mode='temporary'
        if(state?.temporary&&!s.temporary&&s.session)mode='temporary'
        display(s)
        if(s.image)void renderImage(s.image)
      }
    }
  } catch(e) {
    ended=true
    $('net').textContent='连接已关闭'
    $('title').textContent=e.message==='403'?'链接无效':'会话已断开'
    $('detail').textContent='请查看终端中的运行状态和报告。'
    $('phase').textContent='离线'
    $('gate').textContent='不可操作'
    $('screen').hidden=true
    $('empty').textContent='实时预览已关闭'
    $('empty').hidden=false
    $('net').classList.remove('pass')
    $('gate').dataset.tone='hold'
    $('keys').hidden=$('privacy').hidden=true
    $('text').value=''
    document.querySelectorAll('button,textarea').forEach(el=>el.disabled=true)
  }
}
async function command(action){
  if(ended||!state||busy&&!['stop','pause'].includes(action))return
  busy=true
  $('notice').textContent=''
  try {
    const r=await request(action,action==='approve'?{text:state.approval}:['say','temporary','question'].includes(action)?{text:$('text').value}:{})
    if(r.error)$('notice').textContent='指令未接受 · '+r.error
    else if(['say','temporary','question'].includes(action)){ $('text').value=''; $('notice').textContent=action==='question'?'追问已提交。':'已提交新指令。' }
  } catch { $('notice').textContent='未收到确认，请核对终端状态。' }
  finally { busy=false; if(!ended&&state)display(state) }
}
$('saveCase').onclick=()=>command('saveCase')
$('discardCase').onclick=()=>command('discardCase')
$('approve').onclick=()=>command('approve')
$('toggle').onclick=()=>command(state.paused?'resume':'pause')
$('stop').onclick=()=>command('stop')
$('text').oninput=()=>{if(state)compose()}
$('text').onfocus=()=>{if(state?.interactive&&!state.paused)command('pause')}
$('send').onclick=()=>command(mode)
document.addEventListener('keydown',e=>{
  if(e.repeat||e.isComposing||!state)return
  if(e.key==='Escape'&&state.interactive)command('pause')
  if(e.target===$('text')){
    if(e.key==='Enter'&&!e.shiftKey){e.preventDefault();$('send').click()}
  }else if(e.code==='Space'&&!$('toggle').hidden&&!e.target.closest('button')){e.preventDefault();$('toggle').click()}
})
$('outlines').onclick=()=>{
  const hide=$('viewer').classList.toggle('hide-boxes')
  $('outlines').setAttribute('aria-pressed',String(!hide))
}
if(document.fullscreenEnabled){
  $('expand').hidden=false
  $('expand').onclick=async ()=>{
    try {
      if(document.fullscreenElement) await document.exitFullscreen()
      else await document.documentElement.requestFullscreen()
    } catch { $('notice').textContent='浏览器未允许全屏。' }
  }
  document.addEventListener('fullscreenchange',()=>{
    const label=document.fullscreenElement?'退出全屏':'全屏陪看'
    $('expand').setAttribute('aria-label',label)
    $('expand').title=label
  })
}
stream()
