import test from 'node:test'
import assert from 'node:assert/strict'
import { request, feedback, macroTargets } from '../src/protocol.js'

const state = {instance_id:'host-one',host:'connected',stale:false,mixer_connected:true,epoch:7,strips:{'rtn/07':{muted:true}},mute_groups:{9:{muted:false}},snapshots:{epoch:7,supported:true,current:3},recorder:{transport:'recording'}}
test('stale feedback never becomes live button state',() => {
  assert.equal(feedback(state,1000,'muted',{target:'rtn/07',muted:true},2000),true)
  assert.equal(feedback(state,1000,'muted',{target:'rtn/07',muted:true},4500),false)
  assert.equal(feedback(state,1000,'recording',{},4500),false)
  assert.equal(feedback(state,1000,'unavailable',{},4500),true)
  assert.throws(() => request(state,1000,'mute',{},4500),/stale/)
})
test('requests bind explicit outer identity with unique IDs; never export credentials',() => {
  const one = request(state,1000,'mute',{target:'rtn/07',muted:false},2000)
  const two = request(state,1000,'mute',{target:'rtn/07',muted:false},2000)
  assert.equal(one.instance_id,'host-one')
  assert.notEqual(one.request_id,two.request_id)
  assert.equal(one.token,undefined)
})
test('macros validate every actual target before first mutation',() => {
  assert.deepEqual(macroTargets('["rtn/07"]',state,false),[{target:'rtn/07',muted:false}])
  assert.throws(() => macroTargets('["rtn/07","ch/01"]',state,false),/Unavailable/)
  assert.throws(() => macroTargets('["rtn/07","rtn/07"]',state,false),/Duplicate/)
})
test('recorder feedback remains independent of mixer; old snapshot epochs rejected',() => {
  assert.equal(feedback({...state,mixer_connected:false},1000,'recording',{},2000),true)
  assert.equal(feedback({...state,mixer_connected:false},1000,'group',{group:9,muted:false},2000),false)
  assert.equal(feedback(state,1000,'snapshot',{slot:3},2000),true)
  assert.equal(feedback({...state,epoch:8},1000,'snapshot',{slot:3},2000),false)
})
