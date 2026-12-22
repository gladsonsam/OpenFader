// Module backend lifecycle/protocol test through the actual installed base API.
// This is not a Flutter widget/interaction test or a desk protocol suite.
import test, { mock } from 'node:test'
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

test('levels publish only changed values, recheck no feedback and expire',async () => {
  let definitions={},values={},writes=[],checks=0
  const instance=new OpenFader({_isInstanceContext:true,id:'levels',label:'OpenFader',
    setVariableDefinitions:v=>definitions=v,setVariableValues:v=>{writes.push(v);Object.assign(values,v)},
    setActionDefinitions:()=>{},setFeedbackDefinitions:()=>{},checkAllFeedbacks:()=>checks++,updateStatus:()=>{}})
  instance.restart=()=>{}
  await instance.init({capacityRoots:'[]'})
  mock.timers.enable({apis:['setTimeout']})
  try {
    const envelope={schema:'openfader.companion',version:1,instance_id:'host'}
    const live={...envelope,type:'feedback',host:'connected',stale:false,mixer_connected:true,strips:{}}
    const send=levels=>{writes=[];checks=0;instance.receive({...envelope,type:'levels',floor_db:-60,levels})}
    send({'ch/01':-6})
    assert.deepEqual(writes,[],'levels need live feedback from the same host')
    instance.receive(live)
    assert.equal(Object.keys(values).some(id=>id.startsWith('level_')),false,'a CLI without levels adds no variables')
    send({'ch/01':-6,'ret/02':-60,'fxret/01/input':0})
    assert.deepEqual(writes,[{level_ch_01:-6,meter_ch_01:90,level_ret_02:-60,meter_ret_02:0,level_fxret_01_input:0,meter_fxret_01_input:100}])
    assert(definitions.host && definitions.level_ch_01.name.includes('ch/01'))
    send({'ch/01':-12,'ret/02':-60})
    assert.deepEqual(writes,[{level_ch_01:-12,meter_ch_01:80,level_fxret_01_input:'',meter_fxret_01_input:''}])
    send({'ch/01':-12,'ret/02':-60})
    assert.deepEqual(writes,[])
    assert.equal(checks,0)
    mock.timers.tick(1000)
    assert.deepEqual([values.level_ch_01,values.meter_ret_02],['',''],'a silent bridge leaves no frozen level')
    send({'ch/01':-3})
    instance.receive({...live,mixer_connected:false})
    assert.equal(values.level_ch_01,'')
    send({'ch/01':-3})
    instance.receive({...envelope,instance_id:undefined,type:'feedback',host:'disconnected',stale:true,mixer_connected:false})
    assert.equal(values.level_ch_01,'')
  } finally { mock.timers.reset(); await instance.destroy() }
})
