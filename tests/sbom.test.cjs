'use strict';
const t=require('node:test'),assert=require('node:assert/strict'),fs=require('node:fs'),path=require('node:path');
const {browser,engine}=require('../scripts/sbom.cjs'),root=path.join(__dirname,'..');
t('the parts lists cover every locked package and hold nothing private',()=>{
 const lock=JSON.parse(fs.readFileSync(path.join(root,'package-lock.json'),'utf8')),names=new Set(Object.entries(lock.packages).filter(([k])=>k).map(([k,p])=>k.slice(k.lastIndexOf('node_modules/')+13)+'@'+p.version));
 const crates=fs.readFileSync(path.join(root,'engine/Cargo.lock'),'utf8').split('[[package]]').slice(1).filter(b=>/^source = /m.test(b)).length;
 const b=browser({chrome:'1.2.3',node:'4.5.6'}),e=engine();
 assert.equal(b.components.filter(c=>c.purl).length,names.size);assert.equal(e.components.length,crates);
 for(const d of [b,e]){
  assert.equal(d.bomFormat+d.specVersion,'CycloneDX1.6');assert.match(d.serialNumber,/^urn:uuid:[0-9a-f]{8}-[0-9a-f]{4}-5[0-9a-f]{3}-8[0-9a-f]{3}-[0-9a-f]{12}$/);
  assert.equal(new Set(d.components.map(c=>c['bom-ref'])).size,d.components.length);
  for(const c of d.components){assert.ok(c.name&&c.version);for(const h of c.hashes||[])assert.match(h.content,h.alg==='SHA-512'?/^[0-9a-f]{128}$/:/^[0-9a-f]{40,64}$/);}
  assert.doesNotMatch(JSON.stringify(d),/\/Users\/|\/home\/|C:\\\\/);
 }
 assert.deepEqual(b.components.filter(c=>c.scope==='required').map(c=>c.name).sort(),['chromium','electron','node']);
 assert.deepEqual(browser(),browser());
});
