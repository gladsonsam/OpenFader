// Optional CLI integration against an isolated fake local HTTP/WebSocket host.
// No mixer, GUI, hardware or installed Companion configuration is touched.
import test from 'node:test'
import assert from 'node:assert/strict'
import { createServer } from 'node:http'
import { createHash } from 'node:crypto'
import { spawn } from 'node:child_process'
import { createInterface } from 'node:readline'
import { mkdtemp, writeFile, rm } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'

const executable=process.env.OPENFADER_CLI_TEST
const token='private-fixture-token-never-published-0123456789'
async function fixture(instance,descriptor) {
  let mutations=0
  let muted=false
  const sockets=new Set()
  const server=createServer(async (req,res) => {
    assert.equal(req.headers.authorization,`Bearer ${token}`)
    const reply=value => {res.setHeader('Content-Type','application/json');res.end(JSON.stringify(value))}
    if (req.url==='/api/recorder/v1/host') return reply({version:1,instance_id:instance})
    if (req.url==='/api/recorder/v1/state') return reply({transport:'recording',recorded_frames:123,disk_free_bytes:456})
    if (req.url==='/api/automation/v1/state') return reply({version:1,frames:[{type:'sync_epoch',epoch:4},{type:'link',state:'connected'},{type:'state',strips:[{key:'ret/07',name:'Fixture return',muted}]},{type:'mute_group',group:0,muted},{type:'native_snapshots',epoch:4,supported:true,current:muted?2:1}]})
    if (req.url==='/api/automation/v1/command') {
      let data=''
      for await (const chunk of req) data+=chunk
      const command=JSON.parse(data)
      mutations++
      muted=command.args.muted
      return reply({version:1,request_id:command.request_id,status:'completed',ok:true,result:{}})
    }
    res.statusCode=404;res.end()
  })
  server.on('connection',socket => {sockets.add(socket);socket.on('close',()=>sockets.delete(socket))})
  server.on('upgrade',(req,socket) => {
    const accept=createHash('sha1').update(req.headers['sec-websocket-key']+'258EAFA5-E914-47DA-95CA-C5AB0DC85B11').digest('base64')
    socket.write('HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: '+accept+'\r\n\r\n')
    socket.on('data',()=>{})
  })
  await new Promise(resolve=>server.listen(0,'127.0.0.1',resolve))
  await writeFile(descriptor,JSON.stringify({version:1,instance_id:instance,token,endpoint:`http://127.0.0.1:${server.address().port}`}),{mode:0o600})
  return {mutations:()=>mutations,close:async()=>{for(const socket of sockets)socket.destroy();await new Promise(resolve=>server.close(resolve))}}
}

test('CLI bridge follows host restart, rejects old actions and publishes continuous provider feedback',{skip:!executable || process.platform==='win32',timeout:20000},async()=>{
  const dir=await mkdtemp(join(tmpdir(),'openfader-bridge-protocol-'))
  const descriptor=join(dir,'host.json')
  let first,second,child
  try {
    first=await fixture('one',descriptor)
    child=spawn(executable,['companion','--descriptor',descriptor],{stdio:['pipe','pipe','pipe']})
    const lines=createInterface({input:child.stdout})
    const messages=[]
    let notify
    lines.on('line',line=>{assert(!line.includes(token));messages.push(JSON.parse(line));notify?.()})
    const wait=predicate=>new Promise((resolve,reject)=>{
      const check=()=>{const value=messages.find(predicate);if(value){clearTimeout(timer);notify=null;resolve(value)}}
      const timer=setTimeout(()=>reject(new Error('Missing bridge message: '+JSON.stringify(messages))),7000)
      notify=check;check()
    })
    const initial=await wait(v=>v.type==='feedback'&&v.instance_id==='one')
    assert.equal(initial.mute_groups['1'].muted,false)
    child.stdin.write(JSON.stringify({instance_id:'one',request_id:'first',operation:'mute',args:{target:'ret/07',muted:true}})+'\n')
    await wait(v=>v.request_id==='first')
    await wait(v=>v.type==='feedback'&&v.instance_id==='one'&&v.strips['ret/07'].muted===true&&v.snapshots.current===2)
    assert.equal(first.mutations(),1)
    await first.close();first=null
    await wait(v=>v.type==='feedback'&&v.stale&&v.error.includes('session closed'))
    second=await fixture('two',descriptor)
    await wait(v=>v.type==='feedback'&&v.instance_id==='two')
    child.stdin.write(JSON.stringify({instance_id:'one',request_id:'old',operation:'mute',args:{target:'ret/07',muted:true}})+'\n')
    const rejection=await wait(v=>v.request_id==='old')
    assert.equal(rejection.result.status,'rejected')
    assert.equal(second.mutations(),0)
    child.stdin.write(JSON.stringify({instance_id:'two',request_id:'second',operation:'mute',args:{target:'ret/07',muted:true}})+'\n')
    await wait(v=>v.request_id==='second')
    assert.equal(second.mutations(),1)
    const exited=new Promise(resolve=>child.on('exit',resolve))
    child.stdin.end()
    assert.equal(await exited,0)
  } finally {child?.kill();await first?.close();await second?.close();await rm(dir,{recursive:true,force:true})}
})
