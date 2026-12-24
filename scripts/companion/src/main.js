import { InstanceBase, InstanceStatus, combineRgb } from '@companion-module/base'
import { spawn, execFile } from 'node:child_process'
import { createInterface } from 'node:readline'
import { statfs } from 'node:fs/promises'
import { request, feedback, macroTargets, isFresh, levelVariables } from './protocol.js'

export const UpgradeScripts = []
// A press acts within this time or not at all. After it the mixer has up to a second more.
const pressLimit = 2000
// The executable can be away while OpenFader is updated.
const launchAgain = 10000
const text = (id, label, defaultValue = '') => ({ type: 'textinput', id, label, default: defaultValue, useVariables: true })
const number = (id, label, defaultValue, min = 0, max = 65535) => ({ type: 'number', id, label, default: defaultValue, min, max })
// A mixer that does not answer, or is read again, is not there yet.
const mixerState = link => link?.offline ? 'offline' : link?.silent || link?.unread ? 'reconnecting' : link?.state || 'unavailable'
const muted = { type: 'checkbox', id: 'muted', label: 'Muted', default: true }
const recorderActions = ['select_device','set_capture_channel_names','input_meter','configure_monitor','start_monitor','stop_monitor','start_recording','stop_recording','stop','delete_take','set_take_gain','rename_take','recover_take','import_take','export_take','cancel_transfer','load_take','pause','seek','set_loop','set_track_mix','rebind_recovery','return_live','enter_soundcheck','play','accept_current_routing','prepare_soundcheck','enter_manual_soundcheck','listen_take','stop_manual_output','return_manual_live','probe_output','annotate','list_annotations','list_markers','rename_marker','move_marker','delete_marker','restore_marker','export_sections','analyze_channels']

export default class OpenFader extends InstanceBase {
  async init(config) {
    this.config = config
    this.state = null
    this.received = 0
    this.pending = new Map()
    this.waiting = []
    this.capacity = []
    this.levels = {}
    this.variables = Object.fromEntries(['host','mixer','snapshot','snapshot_name','recording','recording_minutes','recording_gib','take','frames','recorder_free_bytes','capacity','last_result','last_error','last_response','bridge_pid','bridge_lifecycle','bridge_last_exit','bridge_stderr_bytes','bridge_lines'].map((id) => [id,{name:id.replaceAll('_',' ')}]))
    this.setVariableDefinitions(this.variables)
    this.defineActions()
    this.defineFeedbacks()
    this.restart()
    this.timer = setInterval(() => this.publish(), 750)
    this.capacityTimer = setInterval(() => this.readCapacity(), 10000)
    void this.readCapacity()
  }
  getConfigFields() {
    return [
      { ...text('cli', 'Installed OpenFader CLI executable', process.platform === 'win32' ? 'openfader-cli.exe' : 'openfader-cli'), width: 12, useVariables: false },
      { ...text('descriptor', 'Private descriptor path override (optional)'), width: 12, useVariables: false },
      { ...text('capacityRoots', 'Read-only capacity roots (JSON array)', process.platform === 'win32' ? JSON.stringify(['C:\\','D:\\']) : '[]'), width: 12, useVariables: false },
    ]
  }
  async configUpdated(config) { this.config = config; this.restart('configuration update'); await this.readCapacity() }
  stop(reason = 'restart') {
    clearTimeout(this.restartTimer)
    const child = this.child
    this.child = null
    if (child) this.log('debug',`CLI bridge stopped: ${reason}`)
    child?.stdin.end()
    child?.kill()
    this.state = null
    this.instance = null
    this.received = 0
    this.heard = undefined
    this.showLevels({})
    for (const [id, item] of this.pending) {
      clearTimeout(item.timer)
      item.reject(new Error(`Outcome uncertain for ${id}; inspect state before another action`))
    }
    this.pending.clear()
  }
  async destroy() { this.destroyed = true; clearInterval(this.timer); clearInterval(this.capacityTimer); this.stop('module shutdown'); this.release() }
  restart(reason = 'restart') {
    this.stop(reason)
    this.bridgeLifecycle = 'starting'
    this.bridgeLines = 0
    this.bridgeStderrBytes = 0
    this.permissionDenied = false
    this.startError = null
    const args = ['companion']
    if (this.config.descriptor) args.push('--descriptor',this.config.descriptor)
    this.updateStatus(InstanceStatus.Connecting)
    let child
    try {
      child = spawn(this.config.cli || (process.platform === 'win32' ? 'openfader-cli.exe' : 'openfader-cli'), args, { windowsHide: true, shell: false, stdio: ['pipe','pipe','pipe'] })
    } catch (error) {
      this.launchError(error)
      return
    }
    this.child = child
    child.on('spawn',() => {
      if (child !== this.child) return
      this.bridgeLifecycle = 'running'
      this.launchCode = null
      this.log('info',`CLI bridge spawned (pid ${child.pid})`)
      this.publish()
    })
    const lines = createInterface({ input: child.stdout, crlfDelay: Infinity })
    lines.on('line',(line) => {
      if (child !== this.child) return
      this.bridgeLines = Math.min((this.bridgeLines || 0) + 1,2147483647)
      if (line.length > 16 * 1024 * 1024) { child.kill(); return }
      try { this.receive(JSON.parse(line)) } catch { this.log('warn','Invalid bridge response') }
    })
    // Credentials and raw host diagnostics are never imported into Companion.
    child.stderr.on('data',bytes => { this.bridgeStderrBytes = Math.min((this.bridgeStderrBytes || 0) + bytes.length,2147483647) })
    child.stdin.on('error', () => {})
    child.on('error',error => { if (child === this.child) this.launchError(error) })
    child.on('close',(code,signal) => {
      lines.close()
      if (this.child !== child) return
      const safeCode = Number.isInteger(code) ? String(code) : 'none'
      const safeSignal = typeof signal === 'string' && /^[A-Z0-9]{1,32}$/.test(signal) ? signal : 'none'
      this.bridgeLastExit = `code ${safeCode}; signal ${safeSignal}; stderr bytes ${this.bridgeStderrBytes || 0}; lines ${this.bridgeLines || 0}`
      this.bridgeLifecycle = 'exited'
      this.log('warn',`CLI bridge exited (${this.bridgeLastExit})`)
      this.stop('child exited')
      this.publish()
      this.restartLater()
    })
  }
  restartLater() {
    clearTimeout(this.restartTimer)
    if (this.destroyed || this.permissionDenied) return
    this.restartTimer = setTimeout(() => this.restart(),this.startError ? launchAgain : 2000)
  }
  launchError(error) {
    this.bridgeLifecycle = 'launch failed'
    const code = typeof error?.code === 'string' && /^[A-Z0-9_]{1,40}$/.test(error.code) ? error.code : 'unknown'
    if (this.launchCode !== code) this.log('warn',`CLI bridge launch failed (${code})`)
    this.launchCode = code
    this.permissionDenied = error?.code === 'ERR_ACCESS_DENIED'
    this.startError = this.permissionDenied ? 'Child-process permission denied; enable the permission requested by this module' : 'Cannot launch installed CLI; check the executable path'
    this.publish()
    this.restartLater()
  }
  receive(message) {
    if (message.schema !== 'openfader.companion' || message.version !== 1) return
    if (message.type === 'feedback') {
      // A moment without the host is no other host. Its receipts can still come.
      if (this.instance && message.instance_id && message.instance_id !== this.instance) {
        for (const [id,item] of this.pending) { clearTimeout(item.timer); item.reject(new Error(`Host changed; outcome uncertain for ${id}. No action was replayed`)) }
        this.pending.clear()
      }
      this.instance = message.instance_id || this.instance
      this.state = message; this.received = this.heard = performance.now(); this.publish()
      if (isFresh(this.state,this.received)) this.release()
      if (!message.mixer_connected) this.showLevels({})
    }
    if (message.type === 'levels' && message.instance_id === this.state?.instance_id) this.showLevels(levelVariables(message.levels,message.floor_db))
    if (message.type === 'result') {
      const item = this.pending.get(message.request_id)
      if (!item) return
      clearTimeout(item.timer)
      this.pending.delete(message.request_id)
      this.setVariableValues({ last_result: message.result.status || 'observed', last_error: message.result.error || '', last_response: JSON.stringify(message.result).slice(0,65536) })
      // From a CLI that is older than this module.
      if (message.result.error === 'Unknown tool.') message.result.error = 'Update OpenFader on this computer to use this'
      if (message.result.ok === false || message.result.status === 'uncertain') item.reject(new Error(message.result.error || message.result.status))
      else item.resolve(message.result)
    }
  }
  // Levels arrive about ten times a second. Only changed values are published,
  // and no feedback is rechecked, so keys without a level are not redrawn.
  showLevels(next) {
    clearTimeout(this.levelTimer)
    const added = Object.keys(next).filter(id => !(id in this.levels))
    if (added.length) {
      for (const id of added) this.variables[id] = { name: next[id].name }
      this.setVariableDefinitions(this.variables)
    }
    const changed = {}
    for (const id of new Set([...Object.keys(this.levels),...added])) {
      const value = next[id]?.value ?? ''
      if (this.levels[id] !== value) changed[id] = this.levels[id] = value
    }
    if (Object.keys(changed).length) this.setVariableValues(changed)
    if (Object.keys(next).length) this.levelTimer = setTimeout(() => this.showLevels({}),1000)
  }
  // While the host is away for a moment, presses wait here in their order.
  // They were never sent, so none can act twice.
  ready(pressed) {
    if (isFresh(this.state,this.received) || this.startError || this.destroyed) return
    return new Promise(resolve => {
      const waiting = { resolve, timer: setTimeout(() => {
        this.waiting = this.waiting.filter(item => item !== waiting)
        resolve()
      },Math.max(0,pressed + pressLimit - performance.now())) }
      this.waiting.push(waiting)
    })
  }
  release() {
    for (const { resolve, timer } of this.waiting.splice(0)) { clearTimeout(timer); resolve() }
  }
  send(operation,args,pressed = performance.now()) {
    if (performance.now() - pressed > pressLimit) throw new Error('Host did not answer in time; action was not sent')
    const message = request(this.state,this.received,operation,args)
    // The time of the press on the clock of the host, which refuses it when it is too old.
    if (Number.isFinite(this.state.clock_ms) && Number.isFinite(this.heard)) message.made_ms = Math.max(0,Math.floor(this.state.clock_ms + pressed - this.heard))
    if (!this.child?.stdin.writable) throw new Error('CLI disconnected; action was not sent')
    return new Promise((resolve,reject) => {
      const timer = setTimeout(() => {
        this.pending.delete(message.request_id)
        this.setVariableValues({last_result:'uncertain',last_error:`No receipt for ${message.request_id}`})
        reject(new Error(`Outcome uncertain for ${message.request_id}; action will not be retried`))
      },65000 + (args.fade_ms ?? 0))
      this.pending.set(message.request_id,{resolve,reject,timer})
      this.child.stdin.write(JSON.stringify(message) + '\n')
    })
  }
  action(name, options, callback) {
    return { name, options, callback: async (event) => {
      const pressed = performance.now()
      try { await this.ready(pressed); await callback(event.options,pressed) } catch(error) { this.log('error',String(error.message)); this.setVariableValues({last_error:String(error.message)}) }
    } }
  }
  defineActions() {
    const target = text('target','Actual stable strip key')
    const group = number('group','One-based group',1,1)
    const actions = {
      snapshot: this.action('Recall native snapshot',[number('slot','Native slot ID',1,0,4294967295)], (o,at) => this.send('snapshot_recall',{slot:o.slot},at)),
      scene: this.action('Recall local scene',[text('show','Show'),text('name','Scene'),number('fade','Fade time in seconds',0,0,60)],(o,at) => this.send('scene_recall',{show:o.show,name:o.name,fade_ms:Math.round((Number(o.fade) || 0) * 1000)},at)),
      scene_stop: this.action('Stop scene recall',[],(_,at) => this.send('scene_recall_stop',{},at)),
      mute: this.action('Set strip mute',[target,muted],(o,at) => this.send('mute',o,at)),
      mute_toggle: this.action('Toggle observed strip mute',[target],(o,at) => {
        if (!this.state?.mixer_connected || typeof this.state.strips?.[o.target]?.muted !== 'boolean') throw new Error('Strip state unavailable')
        return this.send('mute_toggle',{target:o.target,expected_muted:this.state.strips[o.target].muted},at)
      }),
      group: this.action('Set mute group',[group,muted],(o,at) => this.send('mute_group',o,at)),
      group_toggle: this.action('Toggle observed mute group',[group],(o,at) => {
        if (!this.state?.mixer_connected || typeof this.state.mute_groups?.[o.group]?.muted !== 'boolean') throw new Error('Group state unavailable')
        return this.send('mute_group_toggle',{group:o.group,expected_muted:this.state.mute_groups[o.group].muted},at)
      }),
      macro: this.action('Set explicit input/return macro',[text('targets','JSON array of actual stable keys','[]'),muted],async (o,at) => {
        if (!this.state?.mixer_connected) throw new Error('Mixer disconnected')
        const targets = macroTargets(o.targets,this.state,o.muted)
        const instance = this.state.instance_id
        // Explicit states only, stop at first failed/uncertain receipt. No rollback.
        // Each step has to follow the one before it soon, or the rest is left out.
        let next = at
        for (const args of targets) {
          if (this.state?.instance_id !== instance) throw new Error('Host changed; remaining macro actions were not sent')
          if (performance.now() - next > pressLimit) throw new Error('Host was slow; remaining macro actions were not sent')
          if (args !== targets[0]) next = performance.now()
          await this.send('mute',args,next)
        }
      }),
      recording_start: this.action('Start recording',[text('take_id','New take ID'),text('name','Take name')],(o,at) => this.send('recorder_start',{take_id:o.take_id,...(o.name?{name:o.name}:{})},at)),
      recording_stop: this.action('Stop recording',[],(_,at) => this.send('recorder_command',{action:'stop_recording',args:{}},at)),
      mark: this.action('Mark recording',[text('label','Marker label')],(o,at) => this.send('recording_mark',o,at)),
      annotations: this.action('List recording markers',[text('take_id','Take ID')],(o,at) => this.send('recording_annotations',o,at)),
      export_sections: this.action('Export marked sections',[text('config','Explicit JSON configuration','{"take_id":"","channels":[]}')],(o,at) => this.send('recording_export_sections',JSON.parse(o.config),at)),
      recorder: this.action('Recorder command',[{type:'dropdown',id:'action',label:'Action',default:'stop',choices:recorderActions.map(id => ({id,label:id}))},text('args','Action arguments (JSON)','{}')],(o,at) => this.send('recorder_command',{action:o.action,args:JSON.parse(o.args)},at)),
    }
    for (const slot of [1,2,3]) actions[`snapshot_${slot}`] = this.action(`Recall native snapshot ${slot}`,[],(_,at) => this.send('snapshot_recall',{slot},at))
    this.setActionDefinitions(actions)
  }
  defineFeedbacks() {
    const def = (kind,name,options) => ({ type:'boolean', name, options, defaultStyle:{bgcolor:combineRgb(180,35,35),color:combineRgb(255,255,255)}, callback: event => feedback(this.state,this.received,kind,event.options) })
    this.setFeedbackDefinitions({
      unavailable:def('unavailable','Host stale or mixer disconnected',[]),
      recording:def('recording','Recording active',[]),
      recorder_error:def('recorder_error','Recorder error',[]),
      muted:def('muted','Strip mute state',[text('target','Actual stable key'),muted]),
      group:def('group','Mute group state',[number('group','Group',1,1),muted]),
      snapshot:def('snapshot','Current native snapshot',[number('slot','Slot',1,0,4294967295)]),
    })
  }
  publish() {
    const fresh = isFresh(this.state,this.received)
    const state = fresh ? this.state : null
    this.updateStatus(this.permissionDenied ? InstanceStatus.InsufficientPermissions : (fresh ? InstanceStatus.Ok : InstanceStatus.ConnectionFailure), this.startError || (this.bridgeLifecycle === 'exited' ? `CLI bridge exited: ${this.bridgeLastExit}` : null) || (fresh ? (state.mixer_connected ? 'Host and mixer connected' : 'Host connected; mixer disconnected') : this.state?.error || 'Host feedback stale or disconnected'))
    const slot = state?.snapshots?.current
    const snapshotName = state?.snapshots?.slots?.find(row => row.slot === slot)?.name ?? ''
    const rate = state?.recorder?.sample_rate
    const frames = state?.recorder?.recorded_frames
    const take = state?.recorder?.selected_take_id ?? ''
    const bytes = state?.recorder?.take_storage_id === take ? state?.recorder?.take_storage_bytes : null
    this.setVariableValues({bridge_pid:this.child?.pid || '',bridge_lifecycle:this.bridgeLifecycle || '',bridge_last_exit:this.bridgeLastExit || '',bridge_stderr_bytes:this.bridgeStderrBytes || 0,bridge_lines:this.bridgeLines || 0,snapshot_name:snapshotName,recording_minutes:Number.isFinite(frames)&&Number.isFinite(rate)&&rate>0?(frames/rate/60).toFixed(2):'',recording_gib:Number.isFinite(bytes)?(bytes/1073741824).toFixed(3):'',host:fresh?'connected':'stale',mixer:mixerState(state?.link),snapshot:state?.snapshots?.current ?? '',recording:state?.recorder?.transport || 'unavailable',take:state?.recorder?.selected_take_id || state?.recorder?.take_id || '',frames:state?.recorder?.recorded_frames ?? '',recorder_free_bytes:state?.recorder?.disk_free_bytes ?? '',capacity:JSON.stringify(this.capacity)})
    this.checkAllFeedbacks()
  }
  async readCapacity() {
    try {
      const roots = JSON.parse(this.config.capacityRoots || '[]')
      if (!Array.isArray(roots) || roots.length > 16 || roots.some(root => typeof root !== 'string' || !root.length || root.length > 1024)) throw new Error('Capacity roots must be a JSON string array (up to 16 paths)')
      if (process.platform === 'win32') {
        if (roots.some(root => !/^[A-Za-z]:\\$/.test(root))) throw new Error('Windows capacity roots must be explicit drive roots, e.g. C:\\')
        this.capacity = await new Promise((resolve,reject) => {
          const script = '$ErrorActionPreference="Stop"; $r=ConvertFrom-Json $env:OPENFADER_CAPACITY_ROOTS; $o=@(foreach($p in $r){try{$d=New-Object System.IO.DriveInfo($p); @{root=$p;available_bytes=$d.AvailableFreeSpace;total_bytes=$d.TotalSize}}catch{@{root=$p;error="unavailable"}}}); ConvertTo-Json -Compress -InputObject $o'
          execFile('powershell.exe',['-NoProfile','-NonInteractive','-Command',script],{windowsHide:true,timeout:5000,env:{...process.env,OPENFADER_CAPACITY_ROOTS:JSON.stringify(roots)}},(error,stdout) => error?reject(error):resolve(JSON.parse(stdout)))
        })
      } else {
        this.capacity = await Promise.all(roots.map(async root => { try { const stat = await statfs(root,{bigint:true}); return {root,available_bytes:String(stat.bavail*stat.bsize),total_bytes:String(stat.blocks*stat.bsize)} } catch { return {root,error:'unavailable'} } }))
      }
    } catch(error) { this.capacity = [{error:String(error.message)}] }
    this.publish()
  }
}
