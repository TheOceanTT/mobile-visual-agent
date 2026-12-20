const text = value => typeof value === 'string' && value.trim().length > 0

function fields(value, allowed, path) {
  if (!value || typeof value !== 'object' || Array.isArray(value)) throw Error('invalid_' + path)
  for (const key of Object.keys(value)) {
    if (!allowed.includes(key)) throw Error('unknown_field_in_' + path)
  }
}

function selector(value, path) {
  fields(value, ['id', 'label', 'kind', 'selected'], path)
  if (!text(value.id) && !text(value.label)) throw Error('missing_selector_in_' + path)
  for (const [key, item] of Object.entries(value)) {
    if (key === 'selected' ? typeof item !== 'boolean' : !text(item)) throw Error('invalid_' + path)
  }
}

export function validateScenario(input) {
  fields(input, ['version', 'name', 'app', 'steps'], 'scenario')
  if (input.version !== 1 || !text(input.name) || !text(input.app)) throw Error('invalid_scenario')
  if (!Array.isArray(input.steps) || !input.steps.length) throw Error('missing_steps')
  for (const [i, step] of input.steps.entries()) {
    const path = 'step_' + (i + 1)
    fields(step, ['tap', 'expect', 'instruction', 'watch'], path)
    if ('tap' in step) selector(step.tap, path + '_tap')
    if ('instruction' in step && (!step.tap || !text(step.instruction))) throw Error('invalid_instruction_in_' + path)
    if ('watch' in step && (!step.tap || typeof step.watch !== 'boolean')) throw Error('invalid_watch_in_' + path)
    if (!Array.isArray(step.expect) || !step.expect.length) throw Error('missing_expect_in_' + path)
    step.expect.forEach(item => selector(item, path + '_expect'))
  }
  return input
}

export function match(nodes, selector) {
  const matches = nodes.filter(node =>
    (selector.id === undefined || selector.id === node.identifier) &&
    (selector.label === undefined || selector.label === node.label) &&
    (selector.kind === undefined || selector.kind.toLowerCase() === node.kind?.toLowerCase()) &&
    (selector.selected === undefined || selector.selected === !!node.selected))
  if (matches.length > 1) throw Error('ambiguous_selector')
  return matches[0]
}

export function target(nodes, selector) {
  const node = match(nodes, selector)
  if (!node || node.disabled || node.hittable === false || !node.frame) throw Error('target_unavailable')
  const { x, y, width, height } = node.frame
  if (![x, y, width, height].every(Number.isFinite) || x < 0 || y < 0 || width <= 0 || height <= 0 ||
      x + width > 1 || y + height > 1) throw Error('invalid_bounds')
  return node
}
