const $ = id => document.getElementById(id)
const key = location.hash.slice(1)
const phases = {ready:'等待开始', locating:'定位控件', settling:'等待布局稳定', planning:'模型决策', preview:'动作预告', checking:'复核目标', sent:'等待设备回执', observing:'检查结果'}
const actions = {tap:'点击', longPress:'长按', scroll:'滚动', swipe:'滑动', type:'输入文字', observe:'持续观察', read:'读取', assert:'断言', done:'核对终态'}
let state, seq = 0, busy = false, ended = false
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
  if(s.changed){
    $('gate').textContent='拦截 · 画面已变'
    $('detail').textContent='目标区域发生过变化。旧动作不会派发，可插话改用新指令。'
  }
  if(sent&&s.paused)$('title').textContent='已拦住后续动作'
  $('toggle').hidden=!s.interactive&&!ready
  $('toggle').dataset.playing=String(!s.paused)
  $('toggleLabel').textContent=s.paused?(ready?'开始运行':'继续运行'):'暂停并接管'
  $('toggle').disabled=$('stop').disabled=busy
  $('composer').hidden=!s.interactive&&!s.replay
  if(s.replay) {
    document.querySelector('label').textContent='追问 · 最近 5 秒'
    $('text').placeholder='刚才回复有跳动吗？'
    $('sendLabel').textContent='请模型回看'
    $('hint').textContent=s.answer||'追问和近期选区帧会发给已授权的模型，结果见终端和报告。'
  }
  $('send').disabled=busy||s.pending||!$('text').value.trim()
}
async function poll(){
  if(ended)return
  try {
    const s=await request('frame',{seq})
    if(s.image){
      const img=new Image()
      img.src='data:image/png;base64,'+s.image
      await img.decode()
      $('phone').src=img.src
      $('empty').hidden=true
      $('screen').hidden=false
      seq=s.seq
    }
    display(s)
    setTimeout(poll,85)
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
  if(busy||ended||!state)return
  busy=true
  $('notice').textContent=''
  try {
    const r=await request(action,['say','question'].includes(action)?{text:$('text').value}:{})
    if(r.error)$('notice').textContent='指令未接受 · '+r.error
    else if(['say','question'].includes(action)){ $('text').value=''; $('notice').textContent=action==='say'?'已提交新指令。':'追问已提交。' }
  } catch { $('notice').textContent='未收到确认，请核对终端状态。' }
  finally { busy=false }
}
$('toggle').onclick=()=>command(state.paused?'resume':'pause')
$('stop').onclick=()=>command('stop')
$('text').oninput=()=>{if(state) $('send').disabled=busy||state.pending||!$('text').value.trim()}
$('text').onfocus=()=>{if(state?.interactive&&!state.paused)command('pause')}
$('send').onclick=()=>command(state.replay?'question':'say')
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
poll()
