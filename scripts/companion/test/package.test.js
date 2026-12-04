import test from 'node:test'
import assert from 'node:assert/strict'
import { execFileSync } from 'node:child_process'
import { mkdtemp, readFile, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { pathToFileURL, fileURLToPath } from 'node:url'
import { list, extract } from 'tar'
import { InstanceWrapper } from '@companion-module/host'
import { InstanceBase } from '@companion-module/base'
import { validateManifest } from '@companion-module/base/manifest'

test('installable archive has official layout and bundled module loads without node_modules',async () => {
  const pkg=JSON.parse(await readFile(new URL('../package.json',import.meta.url),'utf8'))
  const archive=fileURLToPath(new URL(`../openfader-local-${pkg.version}.tgz`,import.meta.url))
  await rm(archive,{force:true})
  execFileSync(process.execPath,['package.mjs'],{cwd:new URL('..',import.meta.url)})
  const entries=[]
  await list({file:archive,onReadEntry:entry => entries.push(entry.path)})
  assert(entries.includes('openfader-local/main.js'))
  assert(entries.includes('openfader-local/LICENSE'))
  assert(entries.includes('openfader-local/THIRD-PARTY-NOTICES.txt'))
  assert(entries.includes('openfader-local/companion/manifest.json'))
  assert(!entries.some(entry => entry.includes('node_modules') || entry.includes('host.json')))
  const temp=await mkdtemp(join(tmpdir(),'openfader-companion-bundle-'))
  try {
    await extract({file:archive,cwd:temp})
    const manifest=JSON.parse(await readFile(join(temp,'openfader-local/companion/manifest.json'),'utf8'))
    validateManifest(manifest,false)
    assert.equal(manifest.version,pkg.version)
    assert.equal(manifest.runtime.apiVersion,'2.0.4')
    assert.equal(manifest.license,'GPL-3.0-or-later')
    assert.deepEqual(manifest.runtime.permissions,{'child-process':true})
    const runner=join(temp,'permission-runner.mjs')
    await writeFile(runner, `
      import assert from 'node:assert/strict'
      import Module from './openfader-local/main.js'
      const statuses=[]
      const module=new Module({_isInstanceContext:true,id:'permission-test',label:'OpenFader',
        setVariableDefinitions:()=>{},setVariableValues:()=>{},setActionDefinitions:()=>{},
        setFeedbackDefinitions:()=>{},checkAllFeedbacks:()=>{},updateStatus:(status)=>statuses.push(status)})
      await module.init({cli:process.execPath,capacityRoots:'[]'})
      try {
        if(process.argv[2]==='denied') {
          assert.equal(module.child,null)
          assert.equal(module.permissionDenied,true)
          module.publish()
          assert.equal(statuses.at(-1),'insufficient_permissions')
          assert.equal(module.restartTimer,undefined)
          assert(module.getConfigFields().some(field=>field.id==='cli'))
        } else {
          assert(module.child?.pid>0)
          assert.equal(module.permissionDenied,false)
        }
      } finally {await module.destroy()}
    `)
    const flags=['--permission',`--allow-fs-read=${temp}`]
    execFileSync(process.execPath,[...flags,runner,'denied'],{stdio:'pipe'})
    const granted=manifest.runtime.permissions['child-process']?['--allow-child-process']:[]
    execFileSync(process.execPath,[...flags,...granted,runner,'granted'],{stdio:'pipe'})
    const {default:Module}=await import(pathToFileURL(join(temp,'openfader-local/main.js')))
    const module=new Module({_isInstanceContext:true,id:'packaged',label:'OpenFader'})
    assert.equal(typeof module.init,'function')
    assert.equal(module.getConfigFields().some(field => field.id==='cli'),true)
    const collisions=Object.getOwnPropertyNames(Module.prototype).filter(name=>name!=='constructor' && name in InstanceBase.prototype && !['init','configUpdated','destroy','getConfigFields'].includes(name))
    assert.deepEqual(collisions,[],'Transport helpers must not override InstanceBase APIs')
    const cli=join(temp,'fixture-cli')
    await writeFile(cli,'#!'+process.execPath+'\n'+`
      const label=process.argv.at(-1)
      if(label==='exit7'){process.stderr.write('fixture-secret-must-never-be-logged');process.exit(7)}
      const frame={schema:'openfader.companion',version:1,type:'feedback',instance_id:label,host:'connected',stale:false,mixer_connected:true,strips:{},recorder:{selected_take_id:label}}
      const send=()=>process.stdout.write(JSON.stringify(frame)+'\\n')
      send();setInterval(send,100);process.stdin.resume();process.stdin.on('end',()=>process.exit(0))
    `,{mode:0o700})
    const variables=new Map()
    const statuses=[]
    const host={setStatus:(status,message)=>statuses.push({status,message}),setVariableDefinitions:()=>{},setVariableValues:values=>values.forEach(({id,value})=>variables.set(id,value)),setActionDefinitions:()=>{},setFeedbackDefinitions:()=>{},updateFeedbackValues:()=>{},saveConfig:()=>{}}
    const wrapper=new InstanceWrapper('real-wrapper',host,Module,[],'2.0.4')
    const until=async predicate=>{const deadline=Date.now()+5000;while(!predicate()){if(Date.now()>deadline)throw new Error('Timed out waiting for actual host lifecycle: '+JSON.stringify([...variables]));await new Promise(resolve=>setTimeout(resolve,20))}}
    await wrapper.init({label:'OpenFader lifecycle test',isFirstInit:false,config:{cli,descriptor:'first',capacityRoots:'[]'},secrets:{},lastUpgradeIndex:-1})
    try {
      await until(()=>variables.get('host')==='connected' && variables.get('take')==='first')
      const firstPid=variables.get('bridge_pid')
      assert(firstPid>0)
      await wrapper.configUpdateAndLabel('OpenFader updated',{cli,descriptor:'second',capacityRoots:'[]'},{})
      await until(()=>variables.get('host')==='connected' && variables.get('take')==='second')
      assert.notEqual(variables.get('bridge_pid'),firstPid)
      await wrapper.configUpdateAndLabel('OpenFader exit test',{cli,descriptor:'exit7',capacityRoots:'[]'},{})
      await until(()=>String(variables.get('bridge_last_exit')).includes('code 7'))
      assert.equal(variables.get('bridge_lifecycle'),'exited')
      assert(variables.get('bridge_stderr_bytes')>0)
      assert(!JSON.stringify([...variables]).includes('fixture-secret'))
      assert(!JSON.stringify(statuses).includes('fixture-secret'))
    } finally {await wrapper.destroy()}

  } finally { await rm(temp,{recursive:true,force:true}) }
})
