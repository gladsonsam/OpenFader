// Module backend lifecycle/protocol test through the actual installed base API.
// This is not a Flutter widget/interaction test or a desk protocol suite.
import test from 'node:test'
import assert from 'node:assert/strict'
import OpenFader from '../src/main.js'
import { readFile } from 'node:fs/promises'
import { validateManifest } from '@companion-module/base/manifest'

test('Windows capacity defaults are real single-separator drive roots', () => {
  const descriptor=Object.getOwnPropertyDescriptor(process,'platform')
  try {
    Object.defineProperty(process,'platform',{...descriptor,value:'win32'})
    const instance=new OpenFader({_isInstanceContext:true,id:'roots',label:'OpenFader'})
    const field=instance.getConfigFields().find(field => field.id==='capacityRoots')
    const slash=String.fromCharCode(92)
    assert.deepEqual(JSON.parse(field.default),[`C:${slash}`,`D:${slash}`])
  } finally { Object.defineProperty(process,'platform',descriptor) }
})

test('official base loads module; lifecycle registers usable actions and feedbacks',async () => {
  const captured = {}
  const context = { _isInstanceContext:true, id:'test', label:'OpenFader',
    setVariableDefinitions:v => captured.variables=v,
    setVariableValues:v => captured.values={...captured.values,...v},
    setActionDefinitions:v => captured.actions=v,
    setFeedbackDefinitions:v => captured.feedbacks=v,
    checkAllFeedbacks:() => {}, updateStatus:() => {} }
  const instance = new OpenFader(context)
  // Avoid launching any installed host or touching Companion settings.
  instance.restart = () => {}
  await instance.init({capacityRoots:'[]'})
  try {
    assert.equal(typeof captured.actions.snapshot_1.callback,'function')
    assert.equal(typeof captured.actions.snapshot_2.callback,'function')
    assert.equal(typeof captured.actions.snapshot_3.callback,'function')
    assert.equal(typeof captured.actions.export_sections.callback,'function')
    assert.equal(captured.feedbacks.recording.callback({options:{}}),false)
    assert.equal(captured.feedbacks.unavailable.callback({options:{}}),true)
    const calls = []
    instance.state={host:'connected',instance_id:'test-host',mixer_connected:true,strips:{'rtn/07':{muted:true}}}
    instance.received=Date.now()
    instance.send=async (operation,args) => calls.push({operation,args})
    await captured.actions.mute_toggle.callback({options:{target:'rtn/07'}})
    assert.deepEqual(calls,[{operation:'mute_toggle',args:{target:'rtn/07',expected_muted:true}}])
  } finally { await instance.destroy() }
  const manifest=JSON.parse(await readFile(new URL('../companion/manifest.json',import.meta.url),'utf8'))
  validateManifest(manifest,false)
})
