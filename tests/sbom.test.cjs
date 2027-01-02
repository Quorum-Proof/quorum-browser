'use strict';
const t=require('node:test'),assert=require('node:assert/strict'),fs=require('node:fs'),os=require('node:os'),path=require('node:path'),{spawnSync}=require('node:child_process');
const {browser,engine}=require('../scripts/sbom.cjs'),root=path.join(__dirname,'..');
t('the parts lists cover every locked package and hold nothing private',()=>{
 const lock=JSON.parse(fs.readFileSync(path.join(root,'package-lock.json'),'utf8')),names=new Set(Object.entries(lock.packages).filter(([k])=>k).map(([k,p])=>k.slice(k.lastIndexOf('node_modules/')+13)+'@'+p.version));
 const crates=fs.readFileSync(path.join(root,'engine/Cargo.lock'),'utf8').split('[[package]]').slice(1).filter(b=>/^source = /m.test(b)).length;
 const b=browser({chrome:'1.2.3',node:'4.5.6'}),e=engine();
 assert.equal(b.components.filter(c=>c.purl).length,names.size);assert.equal(e.components.length,crates);
 for(const d of [b,e]){
  assert.equal(d.bomFormat+d.specVersion,'CycloneDX1.6');assert.match(d.serialNumber,/^urn:uuid:[0-9a-f]{8}-[0-9a-f]{4}-5[0-9a-f]{3}-8[0-9a-f]{3}-[0-9a-f]{12}$/);
  assert.equal(new Set(d.components.map(c=>c['bom-ref'])).size,d.components.length);
  for(const c of d.components){assert.ok(c.name&&c.version);for(const h of c.hashes||[])assert.match(h.content,new RegExp('^[0-9a-f]{'+({'SHA-1':40,'SHA-256':64,'SHA-384':96,'SHA-512':128}[h.alg]||'unknown')+'}$'));}
  assert.doesNotMatch(JSON.stringify(d),/\/Users\/|\/home\/|C:\\\\/);
 }
 assert.deepEqual(b.components.filter(c=>c.scope==='required').map(c=>c.name).sort(),['chromium','electron','node']);
 assert.deepEqual(browser(),browser());
 // A package that ships with the app counts as part of it
 lock.packages['node_modules/shipped']={version:'1.0.0'};
 // Also when it is there twice, in either order, or only as an option of the app
 lock.packages['node_modules/a/node_modules/shipped']={version:'1.0.0',dev:true};
 lock.packages['node_modules/b/node_modules/twice']={version:'2.0.0',dev:true};lock.packages['node_modules/twice']={version:'2.0.0'};
 lock.packages['node_modules/maybe']={version:'3.0.0',devOptional:true};lock.packages['node_modules/builds']={version:'4.0.0',dev:true};
 const scope=Object.fromEntries(browser({},lock).components.map(c=>[c.name,c.scope]));
 const licenses={"MIT":0,'(MIT)':1,'(MIT OR Apache-2.0)':1,'Apache-2.0 WITH LLVM-exception':1,'SEE LICENSE IN LICENSE.txt':0,'SEE LICENSE IN A OR B':0,'UNLICENSED':0,'Public domain':0,'MIT / X11':0};
 Object.keys(licenses).forEach((l,i)=>{lock.packages['node_modules/l'+i]={version:'1.0.0',license:l};});
 const said=browser({},lock).components;Object.entries(licenses).forEach(([l,is],i)=>assert.deepEqual(said.find(c=>c.name==='l'+i).licenses,[is?{expression:l}:{license:{name:l}}]));
 assert.deepEqual([scope.shipped,scope.twice,scope.maybe,scope.builds],['required','required','required','excluded']);
});
t('the parts list stops when the Electron versions cannot be read, and passes on no secrets',{skip:process.platform==='win32'&&'The stand-in for Electron is a shell script'},()=>{
 const dir=fs.mkdtempSync(path.join(os.tmpdir(),'qb-sbom-')),out=path.join(dir,'out'),stub=path.join(dir,'electron.cjs');
 const run=(body,...flags)=>{
  const exe=path.join(dir,'electron');fs.writeFileSync(exe,'#!/bin/sh\n'+body+'\n',{mode:0o755});
  fs.writeFileSync(stub,"const M=require('node:module'),o=M._load;M._load=(n,...r)=>n==='electron'?"+JSON.stringify(exe)+":o(n,...r);");
  return spawnSync(process.execPath,['--require',stub,path.join(root,'scripts/sbom.cjs'),out,...flags],{encoding:'utf8',env:{...process.env,SECRET_TOKEN:'do-not-pass'}});
 };
 try{
  const failed=run('echo broken >&2; exit 3');assert.equal(failed.status,1);assert.match(failed.stderr,/could not be read/);assert.deepEqual(fs.readdirSync(out),[]);
  assert.equal(run('exit 3','--without-runtime').status,0);
  const good=run('[ -z "$SECRET_TOKEN" ] || exit 4\necho \'{"chrome":"1.2.3","node":"4.5.6","v8":"7.8.9"}\'');assert.equal(good.status,0,good.stderr);
  assert.ok(JSON.parse(fs.readFileSync(path.join(out,'quorum-browser.cdx.json'),'utf8')).components.some(c=>c.name==='chromium'&&c.version==='1.2.3'));
 }finally{fs.rmSync(dir,{recursive:true,force:true});}
});
