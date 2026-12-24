import { randomUUID } from 'node:crypto'

// Times are those of performance.now(), which a changed clock does not move.
export function isFresh(state, received, now = performance.now()) {
  return Boolean(state?.host === 'connected' && !state.stale && state.instance_id && now - received < 3500)
}
export function request(state, received, operation, args, now = performance.now()) {
  if (!isFresh(state, received, now)) throw new Error('Host feedback is stale; action was not sent')
  return { instance_id: state.instance_id, request_id: randomUUID(), operation, args }
}
export function macroTargets(config, state, muted) {
  const list = JSON.parse(config)
  if (!Array.isArray(list) || !list.length || list.length > 128) throw new Error('Supply an explicit nonempty JSON target array (up to 128)')
  const keys = new Set()
  for (const target of list) {
    if (typeof target !== 'string' || !state.strips?.[target]) throw new Error(`Unavailable target: ${target}`)
    if (keys.has(target)) throw new Error(`Duplicate target: ${target}`)
    keys.add(target)
  }
  return list.map((target) => ({ target, muted }))
}
export function feedback(state, received, kind, options, now = performance.now()) {
  const fresh = isFresh(state, received, now)
  if (kind === 'unavailable') return !fresh || !state.mixer_connected
  if (kind === 'recording') return fresh && state.recorder?.transport === 'recording'
  if (kind === 'recorder_error') return fresh && Boolean(state.recorder?.error || state.recorder?.capture_error || state.recorder?.control_error || state.recorder?.disk_space_error)
  if (!fresh || !state.mixer_connected) return false
  if (kind === 'muted') return state.strips?.[options.target]?.muted === options.muted
  if (kind === 'group') return state.mute_groups?.[options.group]?.muted === options.muted
  if (kind === 'snapshot') return state.snapshots?.epoch === state.epoch && state.snapshots?.supported === true && state.snapshots?.current === options.slot
  return false
}
// One set of variables per strip key: a dBFS reading and the same level on a
// 0-100 scale. A Companion gauge draws an empty value as 0, so only the 0-100
// scale shows an unavailable level as an empty gauge.
export function levelVariables(levels, floor) {
  const values = {}
  if (!(floor < 0)) return values
  for (const [key, db] of Object.entries(levels ?? {})) {
    if (!Number.isFinite(db)) continue
    const id = key.replace(/[^A-Za-z0-9]+/g,'_')
    const level = Math.min(0,Math.max(floor,db))
    values[`level_${id}`] = { value: level, name: `${key} level (dBFS)` }
    values[`meter_${id}`] = { value: Math.round((1 - level / floor) * 1000) / 10, name: `${key} meter (0-100)` }
  }
  return values
}
