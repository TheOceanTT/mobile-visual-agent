import { appendFileSync } from 'node:fs'
import { PNG } from 'pngjs'

// 仅在测试进程注入传输替身，真实代码不提供可重定向密钥的 URL 选项。
const record = data => appendFileSync(process.env.GEMINI_TEST_LOG, JSON.stringify({ pid: process.pid, ...data }) + '\n')
const scenario = process.env.GEMINI_TEST_CASE

if (!process.argv[1].endsWith('/gemini.mjs') && process.env.GEMINI_API_KEY) throw Error('key leaked to child')

globalThis.WebSocket = class {
  constructor(url) {
    if (url.host !== 'generativelanguage.googleapis.com' || url.searchParams.get('key') !== 'mock-secret') throw Error()
    queueMicrotask(() => this.onopen())
  }
  emit(obj) {
    queueMicrotask(() => this.onmessage({ data: Buffer.from(JSON.stringify(obj)) }))
  }
  send(data) {
    const { setup, realtimeInput, toolResponse } = JSON.parse(data)
    if (setup) {
      this.system = setup.systemInstruction.parts[0].text
      const tool = setup.tools[0].functionDeclarations[0]
      this.tool = tool
      record({ model: setup.model, proactive: setup.proactivity?.proactiveVideo, tool: tool.name, behavior: tool.behavior, parameters: tool.parameters })
      if (scenario === 'quota') return this.emit({ error: { code: 429, message: 'mock-secret' } })
      return this.emit({ setupComplete: {} })
    }
    if (toolResponse) {
      const answer = toolResponse.functionResponses[0]
      record({ acknowledged: answer.id, scheduling: answer.scheduling })
      this.followup = answer.scheduling !== 'SILENT'
      if (scenario === 'slow') return setTimeout(() => {
        record({ completed: true })
        this.emit({ serverContent: { turnComplete: true } })
      }, 1700)
      return this.emit({ serverContent: { turnComplete: true } })
    }
    if (realtimeInput.video) {
      const { width, height } = PNG.sync.read(Buffer.from(realtimeInput.video.data, 'base64'))
      record({ width, height, mime: realtimeInput.video.mimeType })
      if (this.waiting) {
        this.waiting = false
        this.emit({ toolCall: { functionCalls: [{ id: 'change', name: 'notify_change', args: { changed: true } }] } })
      }
      if (scenario === 'disconnect') queueMicrotask(() => this.onclose({ code: 1006 }))
      return
    }
    // 旧协议收到工具回执后会继续生成语音，上一轮结束信号可能落到下一次请求中。
    if (scenario === 'watch' && this.followup) {
      this.emit({ serverContent: { turnComplete: true } })
    }
    let result
    if(this.tool.parameters.properties.ticket){
      const input=JSON.parse(realtimeInput.text)
      record({fields:Object.keys(input)})
      const mark=[4,3,2][input.completed]
      const label=input.captions.find(c=>c.mark===mark)?.caption
      result={ticket:input.ticket,...[
        {action:'tap',safe:true,label,mark},
        {action:'swipeUp',safe:true,label,mark,proofMark:3},
        {action:'tap',safe:true,label,mark,proofMark:3},
        {action:'done',proofMark:4}
      ][input.completed]}
      if(scenario==='wrongTicket') result.ticket='old'
      if(scenario==='risk') result.label='购买'
      if(scenario==='earlyDone' && input.completed) result={ticket:input.ticket,action:'done',proofMark:3}
      if(scenario==='opposite' && input.completed) result.action='swipeDown'
      if(scenario==='staleProof' && input.completed) result.proofMark=1
    }else if (this.system.includes('分流')) {
      result = ['task','condition','pipeline'].includes(scenario) ? { kind: 'task' } : { kind: 'observe', seconds: 3 }
    } else if (this.system.includes('定位要持续观察')) {
      result = { state: 'ready', region: { x: 0, y: 0.25, width: 1, height: 0.5 } }
    } else if (this.system.includes('单应用测试助手')) {
      const input = JSON.parse(realtimeInput.text)
      record({ history: input.history.length })
      result = { action: input.history.length ? 'done' : 'tap', ref: 1 }
      if (scenario === 'pipeline') {
        result.ref = 2
        if (!input.history.length) result.then = ['商品','详情'].map(label=>({action:'tap',label,timeoutMs:3000}))
      }
      if (scenario === 'condition' && !input.history.length) {
        this.waiting = true
        result.then = { action: 'longPress', label: '消息', timeoutMs: 4000 }
      }
    } else {
      const { window, followup } = JSON.parse(realtimeInput.text.split('\n')[0])
      record({ frames: window.frames, replay: !!followup })
      result = { finding: 'normal', fromSeq: window.frames[0], toSeq: scenario === 'invalid' ? -1 : window.frames.at(-1) }
    }
    if (scenario === 'no_tool') return this.emit({ serverContent: { turnComplete: true } })
    const args = this.tool.parameters.properties.result ? { result: JSON.stringify(result) } : result
    const call = { id: 'call', name: this.tool.name, args }
    if (scenario === 'duplicate') return this.emit({ toolCall: { functionCalls: [call, call] } })
    this.emit({ toolCall: { functionCalls: [call] } })
  }
  close() {}
}
