// Companion's official build layout, using patched build dependencies.
// Reference: @companion-module/tools 3.0.0 build-util.js (MIT).
import { build } from 'esbuild'
import { create } from 'tar'
import { readFile, writeFile, mkdir, rm, cp, readdir } from 'node:fs/promises'
import { createRequire } from 'node:module'
import { validateManifest } from '@companion-module/base/manifest'
const require = createRequire(import.meta.url)
const pkg = JSON.parse(await readFile(new URL('./package.json',import.meta.url),'utf8'))
const base = require('@companion-module/base/package.json')
const manifest = JSON.parse(await readFile(new URL('./companion/manifest.json',import.meta.url),'utf8'))
if (!/^[a-z0-9-]+$/.test(manifest.id)) throw new Error('Unsafe module ID')
const destination = `pkg/${manifest.id}`
await rm('pkg',{recursive:true,force:true})
await mkdir(destination,{recursive:true})
const bundled = await build({metafile:true,legalComments:'eof',entryPoints:[pkg.main],outfile:`${destination}/main.js`,bundle:true,platform:'node',format:'esm',minify:true,target:'node22'})
await cp(new URL('../../LICENSE',import.meta.url),`${destination}/LICENSE`)
const packages = new Set(Object.keys(bundled.metafile.inputs).map(path => path.match(/^(.*node_modules\/(?:@[^/]+\/)?[^/]+)\//)?.[1]).filter(Boolean))
const notices=[]
for (const path of [...packages].sort()) {
  const info=JSON.parse(await readFile(`${path}/package.json`,'utf8'))
  notices.push(`${info.name} ${info.version} — ${info.license || 'See upstream license'}`)
  for (const name of await readdir(path)) if (/^(license|copying|notice)(\.|$)/i.test(name)) {
    try { notices.push(await readFile(`${path}/${name}`,'utf8')) } catch {}
  }
}
await writeFile(`${destination}/THIRD-PARTY-NOTICES.txt`,notices.join('\n\n'))
await cp('companion',`${destination}/companion`,{recursive:true})
manifest.runtime = {...manifest.runtime,entrypoint:'../main.js',api:'nodejs-ipc',apiVersion:base.version}
manifest.version = pkg.version
manifest.isPrerelease = false
validateManifest(manifest,false)
await writeFile(`${destination}/companion/manifest.json`,JSON.stringify(manifest))
await writeFile(`${destination}/package.json`,JSON.stringify({name:manifest.name,version:manifest.version,license:manifest.license,type:'module',dependencies:{}}))
const archive = `${manifest.id}-${manifest.version}.tgz`
await create({file:archive,gzip:true,cwd:'pkg'},[manifest.id])
console.log(`Created ${archive}`)
