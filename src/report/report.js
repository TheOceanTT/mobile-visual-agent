'use strict';
const $=id=>document.getElementById(id), r=JSON.parse($('data').textContent);
function add(parent,tag,txt,cls=''){const el=document.createElement(tag);el.className=cls;el.textContent=txt;parent.append(el);return el}
const colors={pass:'teal',fail:'red',error:'red',review:'amber',stopped:'dim',normal:'teal',idle:'dim',uncertain:'amber'};
const tone=k=>'var(--'+(colors[k]||'red')+')';
const states={pass:'通过',fail:'未通过',review:'需复核',error:'执行出错',stopped:'已停止',running:'未完成'};
const names={normal:'未见异常',idle:'未见活动',uncertain:'需复核',jump:'异常跳动',stall:'可见停顿',flicker:'画面闪烁',detached:'脱离底部',other:'其他异常',pending:'未完成'};
const sec=ms=>(ms/1000).toFixed(2)+'s';
$('date').textContent=new Date(r.started).toLocaleString('zh-CN',{hour12:false});
$('title').textContent=r.mode==='observe'?'持续观察报告':'操作任务报告';
$('status').textContent=states[r.status]; $('status').style.setProperty('--tone',tone(r.status));
$('answer').textContent=r.answer;
if (r.interventions) $('reason').textContent='人工插话 '+r.interventions+' 次 · '+(r.reason || '')
else if(r.status==='error'||(r.vision&&r.reason))$('reason').textContent=r.reason;
else if(r.summary?.uncoveredEvents>0)$('reason').textContent='另有 '+r.summary.uncoveredEvents+' 个候选事件未取齐对照帧，请结合录像复核。';

const actions = {read:'读取', tap:'点击', longPress:'长按', scroll:'滚动', swipe:'滑动', type:'输入', wait:'等待', done:'结束', assert:'检查'}
function metrics(values) {
  $('metrics').hidden = false
  for (const [label, value, unit] of values) {
    const metric = add($('metrics'),'div','')
    add(metric,'small',label)
    add(metric,'strong',value ?? '—')
    if (unit) add(metric,'span',unit)
  }
}

function zoom(src, caption) {
  $('large').src = src
  $('caption').textContent = caption
  $('lightbox').showModal()
}
$('close').onclick = () => $('lightbox').close()

function strip(row, step) {
  const points = step.timeline
  if (!points.length && step.anomalyMs == null) return
  const labels = {after:'终态', before:'回退', unknown:'待确认'}
  if (points.length) {
    const line = add(row,'div','','strip')
    line.setAttribute('role','img')
    line.setAttribute('aria-label','按采样顺序显示的 '+points.length+' 帧状态')
    for (const p of points) {
      const bar = add(line,'i','')
      bar.dataset.state = p.state
      bar.title = p.ms+' ms · '+labels[p.state]
    }
  }
  const legend = add(row,'div','','legend')
  for (const [key, cls] of [['after','pass'],['before','fail'],['unknown','review']]) {
    const n = points.filter(p => p.state === key).length
    if (n) add(legend,'span',labels[key]+' '+n+' 帧',cls)
  }
  if (step.anomalyMs != null) add(legend,'time','首次异常 · '+step.anomalyMs+' ms')
}

function proofs(row, index) {
  let proof
  for (const [key,label] of [['before','操作前'],['failure','异常帧'],['after','操作后']]) {
    const image = $('step-'+index+'-'+key)
    if (!image) continue
    proof ??= add(row,'div','','proof')
    const figure = add(proof,'figure','',key === 'failure'?'fail':'')
    add(figure,'figcaption',label)
    const open = add(figure,'button','')
    const pic = add(open,'img','')
    pic.src = image.textContent
    pic.alt = '放大'+label
    open.onclick = () => zoom(pic.src,'步骤 '+index+' · '+label)
  }
}

if (r.vision) {
  $('title').textContent='纯视觉 · '+(r.vision.local?'本地回归':'首次探索')
  const geo = r.vision.geometry
  if(geo) add($('steps'),'small',[r.driver,r.vision.provider,'画面 '+geo.video.join('×'),'输入 '+geo.input.join('×'),'方向 '+geo.rotation*90+'°'].join(' · '))
  add($('steps'),'small','初始化 '+(r.vision.setupMs??'—')+' ms'+(r.visualCaseSaved?' · 已保存 visual-case.json':''))
}
if (r.steps.length) {
  $('steps').hidden = false
  add($('steps'),'h2','操作记录')
  if (r.mode !== 'observe') {
    const elapsed = r.elapsedMs ?? (Date.parse(r.finished) - Date.parse(r.started))
    metrics([
      ['执行步骤',r.steps.length,'步'],
      ['通过步骤',r.steps.filter(s => s.status === 'pass').length,'步'],
      r.vision ? ['模型决策',r.vision.modelTurns,'次'] : ['动作观察帧',r.steps.reduce((n,s) => n+(s.frames ?? 0),0),'帧'],
      ['总耗时',Number.isFinite(elapsed)?(elapsed/1000).toFixed(1):'—','秒']
    ])
  }
  if (r.uiTree) add($('steps'),'small',`读树 ${r.uiTree.reads} 次 · 定位缓存命中 ${r.uiTree.cacheHits} 次 · 增量更新 ${r.uiTree.patches} 次 · 复用 ${r.uiTree.reusedNodes} 个节点`)
  for (const [i,s] of r.steps.entries()) {
    const step = add($('steps'),'div','','step '+s.status)
    const row = add(step,'div','','row')
    add(row,'span',String(i+1).padStart(2,'0'),'index')
    add(row,'b',(s.temporary?'临时 · ':'')+(actions[s.action]||'准备'))
    if (s.frames != null) add(row,'small',s.frames+' 帧')
    add(row,'span',states[s.status]||s.status,'tag')
    if (s.timing) {
      const labels = {locateMs:'匹配',gateMs:'门禁',frameAgeMs:'帧龄',captureMs:'采集', decisionMs:'决策', conditionMs:'条件处理', settleMs:'稳定检查', dispatchMs:'派发时刻 +', ackMs:'回执', responseMs:'结果确认', totalMs:'总计'}
      const times = Object.entries(labels).filter(([k]) => s.timing[k] != null).map(([k,label]) => label+' '+s.timing[k]+' ms')
      if (s.beforeSeq) times.push('动作前 #'+s.beforeSeq)
      if (s.receipt) times.push(s.receipt==='acknowledged'?(r.driver==='scrcpy'?'触控已写入':'驱动已应答'):'回执未知')
      if (s.proofSeq) times.push('验收帧 #'+s.proofSeq)
      if (s.planned) times.unshift('预排 '+s.planned+' 步')
      if (s.prefetched) times.unshift('复用上一页定位')
      if (s.gate) times.unshift({fast:'快速复核',preview:'动作预告',approval:'单次批准'}[s.gate])
      if (s.plannerSession) times.push('规划视频 '+s.plannerSession.videoFrames+' 帧（含主动预览 '+s.plannerSession.previewFrames+' 帧）')
      if (s.proactive) times.unshift('模型提示变化')
      add(step,'small',times.join(' · '))
    }
    if (s.reason) add(step,'div',s.reason,'cause')
    strip(step,s)
    proofs(step,i+1)
  }
}
if (r.mode==='task' && (r.sessionWindows?.length || r.replays?.length)) {
  $('steps').hidden = false
  add($('steps'),'h2','会话观察')
  for(const [label, windows] of [['异常送检',r.sessionWindows],['手动回看',r.replays]]) {
    for(const w of windows || []) {
      const finding=w.result?.finding || 'pending'
      const entry=add($('steps'),'div','','step '+(['normal','idle'].includes(finding)?'pass':'review'))
      add(entry,'b',label+' · '+names[finding])
      add(entry,'div',sec(w.startMs)+' – '+sec(w.endMs)+' · '+(w.frames?.length||0)+' 帧','cause')
    }
  }
}
const samples=r.samples||[], stats=r.summary||{};
if(samples.length)show();
else if (r.mode === 'observe') $('notes').textContent = '未取得完整的观察样本。'
else $('notes').textContent = document.querySelector('.proof')
  ? '报告包含授权保存的裁片，分享前请检查隐私。'
  : '此报告未嵌入截图。'
function show(){
 const duration=r.status==='error'&&!r.summary?.requests?Math.max(1,samples.at(-1).ms):r.durationMs, bySeq=new Map(samples.map(s=>[s.seq,s]));
 const events=[];
 for(const [group,replay] of [[r.windows,false],[r.replays,true]])for(const w of group||[]){
   const d=w.result, kind=d?.finding||'pending';
   events.push({kind,replay,start:bySeq.get(d?.fromSeq)?.ms??w.startMs,end:bySeq.get(d?.toSeq)?.ms??w.endMs,hot:!['normal','idle'].includes(kind)});
 }
 events.sort((a,b)=>a.start-b.start);
 const hot=events.filter(e=>e.hot), marks=events.filter(e=>!e.replay||e.hot);
 const movie=$('movie'), video=$('video'), frames=samples.filter(s=>$('frame-'+s.seq)), media=!!(movie||frames.length);
 $('metrics').hidden=$('layout').hidden=false;
 $('media').hidden=!media;$('layout').classList.toggle('solo',!media);
 metrics([
   ['观察时长',duration/1000,'秒'], ['采集帧数',samples.length,'帧'],
   ['最大采样间隔',stats.maxGapMs,'ms'], ['异常窗口',stats.anomalies,'个']
 ])
 const seek=$('seek'); seek.max=duration;
 for(let i=0;i<=4;i++)add($('ticks'),'span',Number((i*duration/4000).toFixed(2))+'s');
 for(const e of marks){
   const mark=add($('track'),'button','','segment');mark.style.left=e.start/duration*100+'%';mark.style.width=(e.end-e.start)/duration*100+'%';
   mark.style.setProperty('--tone',tone(e.kind));mark.title=names[e.kind]+' '+sec(e.start);mark.onclick=()=>jump(e.start);
 }
 let all=!hot.length;
 function renderEvents(){
   $('events').replaceChildren();$('filter').hidden=!hot.length||hot.length===events.length;
   $('filter').textContent=all?'只看重点':'全部窗口 ('+events.length+')';
   $('eventTitle').textContent=all?'观察窗口':'重点片段';
   for(const e of (all?events:hot)){
     const row=add($('events'),'button','','event');row.style.setProperty('--tone',tone(e.kind));
     add(row,'span','','dot');add(row,'b',names[e.kind]);if(e.replay)add(row,'small','追问回看');
     add(row,'time',sec(e.start)+' – '+sec(e.end));add(row,'span','›','arrow');
     row.onclick=()=>jump(e.start);e.row=row;
   }
   if(!events.length)add($('events'),'small','没有已分析的窗口');
 }
 $('filter').onclick=()=>{all=!all;renderEvents();update(+seek.value)};renderEvents();
 const plots=[];
 function chart(label,unit,color,fn){
   const values=samples.map(fn), valid=values.filter(Number.isFinite);
   const panel=add($('plots'),'div','','chart'), head=add(panel,'div','','section');
   add(head,'h2',label);const readout=add(head,'span','','mono');
   if(!valid.length){add(panel,'small','没有可靠的位移或边缘样本');return}
   const wrap=add(panel,'div','','plot'), canvas=add(wrap,'canvas',''), cursor=add(wrap,'div','','cursor');
   const lo=Math.min(0,...valid),hi=Math.max(1,...valid);
   const scaleLabel=add(head,'span',Number(lo.toFixed(1))+' … '+Number(hi.toFixed(1)),'scale');
   head.insertBefore(scaleLabel,readout);
   const paint=()=>{
     const w=wrap.clientWidth,h=86,scale=window.devicePixelRatio||1;
     canvas.width=w*scale;canvas.height=h*scale;
     const ctx=canvas.getContext('2d');ctx.scale(scale,scale);
     const x=t=>w*t/duration,y=v=>6+(hi-v)/(hi-lo)*(h-12);
     for(const e of hot){ctx.fillStyle=getComputedStyle(e.row.firstElementChild).color;ctx.globalAlpha=.09;ctx.fillRect(x(e.start),0,Math.max(2,x(e.end-e.start)),h)}
     ctx.globalAlpha=1;ctx.strokeStyle=getComputedStyle($('metrics')).borderTopColor;
     for(const level of [0,hi,lo]){ctx.beginPath();ctx.moveTo(0,y(level));ctx.lineTo(w,y(level));ctx.stroke()}
     readout.style.color='var(--'+color+')';ctx.strokeStyle=ctx.fillStyle=getComputedStyle(readout).color;ctx.lineWidth=1.7;ctx.beginPath();
     let prev=false;
     values.forEach((v,i)=>{if(!Number.isFinite(v)){prev=false;return}
       const a=x(samples[i].ms),b=y(v);if(prev&&samples[i].gapMs<=250)ctx.lineTo(a,b);else ctx.moveTo(a,b);
       ctx.fillRect(a-1,b-1,2,2);prev=true});
     ctx.stroke();
   };
   new ResizeObserver(paint).observe(wrap);
   canvas.onclick=e=>jump(e.offsetX/canvas.clientWidth*duration);
   plots.push(i=>{readout.textContent=Number.isFinite(values[i])?values[i].toFixed(1)+' '+unit:'—';cursor.style.left=+seek.value/duration*100+'%'});
 }
 chart('垂直速度','px/s','teal',s=>s.dy!=null&&s.gapMs>0&&s.gapMs<=250?s.dy*1000/s.gapMs:null);
 chart('底部边缘距离','px','blue',s=>s.bottomGapPx);
 chart('画面变化','%','teal',s=>s.changedPpm/10000);
 function nearest(a,t){let l=0,h=a.length-1;while(l<h){let m=(l+h)>>1;if(a[m].ms<t)l=m+1;else h=m}return l&&t-a[l-1].ms<a[l].ms-t?l-1:l}
 let selected;
 function update(t){
   seek.value=t;$('clock').textContent=sec(t)+' / '+sec(duration);
   const idx=nearest(samples,t);for(const draw of plots)draw(idx);
   for(const e of events)if(e.row)e.row.setAttribute('aria-current',String(e.start<=t&&t<=e.end));
   if(!frames.length)return;
   const point=frames[nearest(frames,t)];
   if(selected!==point){
      selected?.button?.setAttribute('aria-current','false');selected=point;
      selected.button.setAttribute('aria-current','true');
      const bar=$('thumbs');bar.scrollLeft=selected.button.offsetLeft-bar.offsetLeft-bar.clientWidth/2+30;
      $('still').src=$('frame-'+point.seq).textContent;
      $('frameInfo').textContent='最近关键帧 #'+point.seq+' · '+sec(point.ms);
   }
 }
 function jump(t){if(movie){video.pause();video.currentTime=Math.ceil(t*30/1000)/30}update(t)}
 seek.oninput=()=>jump(+seek.value);
 $('expand').hidden=$('gallery').hidden=!frames.length;
 $('mediaTitle').textContent=movie?'选区回放':'关键帧预览';
 $('still').hidden=!!movie;
 $('expand').onclick=$('still').onclick=()=>zoom($('still').src,$('frameInfo').textContent);
 for(const p of frames){
   p.button=add($('thumbs'),'button','','thumb');const img=add(p.button,'img','');img.loading='lazy';img.src=$('frame-'+p.seq).textContent;img.alt='帧 '+p.seq;
   add(p.button,'span',sec(p.ms));p.button.onclick=()=>jump(p.ms);
 }
 const initial=hot[0]?.start||0;
 if(movie){
   video.hidden=false;
   if(frames.length)video.poster=$('frame-'+frames[nearest(frames,initial)].seq).textContent;
   video.onloadedmetadata=()=>jump(initial);
   video.ontimeupdate=()=>{if(!video.paused||Math.abs(video.currentTime*1000-seek.value)>34)update(video.currentTime*1000)};
   video.onerror=()=>{$('mediaTitle').textContent='无法解码录像';video.hidden=true;$('still').hidden=!frames.length};
   video.src=movie.textContent;
 }
 update(initial);
 $('notes').textContent=[media?'报告包含授权保存的画面，分享前请检查隐私。':'未保存录像或关键帧。', '点击时间轴、曲线或片段可定位。速度向下为正，距离按选区最低可辨边缘估算，缺少可靠样本时留空。两者均为解码像素，无法直接证明列表滚动位置或渲染帧率。'].join(' ');
}
