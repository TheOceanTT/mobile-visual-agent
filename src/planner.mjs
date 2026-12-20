import { createInterface } from 'node:readline'
import { planningPrompt } from './model.mjs'

// 部分系统列表把字段名和值合并在无障碍标签中。
export function field(label) {
  const match = /^([^、：:]+)[、：:]\s*(.+)$/.exec(label)
  return match ? { label: match[1].trim(), value: match[2].trim() } : { label }
}

const key = text => text.replace(/\s+/g, '').toLowerCase()

function parseCommand(text) {
  const clause = text.replace(/^(?:请|帮我|然后|接着|再|最后|并)+/u, '').trim()
  if (/^返回(上一级|上一页)?$/.test(clause)) return { action: 'back' }
  if (/^返回(两|2)次$/.test(clause)) return [{ action: 'back' }, { action: 'back' }]
  const match = /^(点击|点按|打开|进入|切到|切换到|选择|读取|读出|查看|确认|检查|验证)\s*(.+)$/.exec(clause)
  if (!match) throw Error('unsupported_local_command')
  const label = match[2].trim().replace(/^[「“"](.+)[」”"]$/, '$1')
  if (!label) throw Error('empty_label')
  const action = /^(确认|检查|验证)$/.test(match[1]) ? 'assert' :
    /^(读取|读出|查看)$/.test(match[1]) ? 'read' : 'tap'
  return { action, label }
}

// 显式的离线语法，只按完整名称匹配，不能理解的整句在操作前拒绝。
export function localPlanner(task) {
  const commands = task.trim().replace(/[。！]$/, '').split(/[，,；;。\n]/).map(s => s.trim()).flatMap(parseCommand)
  return ({ nodes, history }) => {
    const command = commands[history.length]
    if (!command) return { action: 'done', ref: nodes[0]?.ref }
    const { action, label } = command
    const back = action === 'back'
    const tap = back || action === 'tap'
    let matches = nodes.filter(n => back ? n.back : n.label === label || n.id === label)
    if (action === 'read') {
      const rows = nodes.filter(n => {
        const row = field(n.label)
        return key(row.label) === key(label) && (row.value || n.hasValue)
      })
      if (rows.length) matches = rows
    }
    if (tap) matches = matches.filter(n => n.tappable)
    if (!tap && matches.some(n => n.hasValue)) matches = matches.filter(n => n.hasValue)
    if (matches.length > 1 && matches.some(n => n.tappable)) matches = matches.filter(n => n.tappable)
    if (matches.length !== 1) throw Error(matches.length ? 'ambiguous_selector' : 'target_not_found')
    return { action: tap ? 'tap' : action, ref: matches[0].ref }
  }
}

// 宿主 AI 通过标准输入输出逐步交互，凭据和模型由宿主管理。
export function hostPlanner() {
  const reader = createInterface({ input: process.stdin, terminal: false })
  const lines = reader[Symbol.asyncIterator]()
  let turn = 0
  return {
    async plan(observation, signal) {
      const current = ++turn
      process.stdout.write(JSON.stringify({ turn: current, prompt: planningPrompt, ...observation }) + '\n')
      const close = () => reader.close()
      signal.addEventListener('abort', close, { once: true })
      try {
        const line = await lines.next()
        signal.throwIfAborted()
        if (line.done) throw Error('host_disconnected')
        const { turn, ...decision } = JSON.parse(line.value)
        if (turn !== current) throw Error('wrong_turn')
        return decision
      } finally {
        signal.removeEventListener('abort', close)
      }
    },
    close: () => reader.close()
  }
}
