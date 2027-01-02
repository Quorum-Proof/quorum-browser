'use strict';
// Writes a parts list for the desktop browser and one for the workflow engine, in
// CycloneDX 1.6. It reads the two lock files and the installed Electron, and uses no
// network, so the same commit always gives the same list. Without Electron it stops.
const fs=require('node:fs'),path=require('node:path'),crypto=require('node:crypto');
const {execFileSync}=require('node:child_process');
const root=path.join(__dirname,'..'),read=f=>fs.readFileSync(path.join(root,f),'utf8');
const sha=s=>crypto.createHash('sha256').update(s).digest('hex');
const npmPurl=(name,version)=>'pkg:npm/'+name.replace('@','%40')+'@'+version;
// npm also allows words such as SEE LICENSE IN LICENSE.txt, which are a name and not an expression.
const license=s=>/^[\w.+:()-]+(?: [\w.+:()-]+)*$/.test(s)&&(/ (?:AND|OR|WITH) /.test(s)||/^\([\w.+-]+\)$/.test(s))&&!/^(?:SEE|UNLICENSED)\b/i.test(s)?{expression:s}:{license:{name:s}};
const byRef=(a,b)=>a['bom-ref']<b['bom-ref']?-1:1;
function document(name,version,components){
 const main={type:'application',name,version,'bom-ref':name+'@'+version,purl:'pkg:github/quorum-proof/quorum-browser@'+version+(name==='quorum-browser'?'':'#engine'),licenses:[{license:{id:'Apache-2.0'}}]};
 const id=sha(JSON.stringify([main,components]));
 return {bomFormat:'CycloneDX',specVersion:'1.6',serialNumber:'urn:uuid:'+[id.slice(0,8),id.slice(8,12),'5'+id.slice(13,16),'8'+id.slice(17,20),id.slice(20,32)].join('-'),version:1,
  metadata:{component:main,tools:{components:[{type:'application',name:'scripts/sbom.cjs'}]}},components};
}
function browser(runtime={},lock=JSON.parse(read('package-lock.json'))){
 const pkg=JSON.parse(read('package.json')),seen=new Map();
 for(const [where,p] of Object.entries(lock.packages)){
  if(!where)continue;
  const name=where.slice(where.lastIndexOf('node_modules/')+13),purl=npmPurl(name,p.version);
  // Electron is a build dependency to npm, but it is inside the app that people install.
  // The lock file says which others only build it. One that is installed twice, or that the
  // app may use as an option, counts as inside.
  const inside=name==='electron'||!p.dev||seen.get(purl)?.scope==='required';
  seen.set(purl,{type:name==='electron'?'framework':'library',name,version:p.version,'bom-ref':purl,purl,scope:inside?'required':'excluded',
   ...(p.license?{licenses:[license(p.license)]}:{}),
   ...(p.integrity?{hashes:p.integrity.split(' ').map(x=>({alg:x.split('-')[0].replace('sha','SHA-'),content:Buffer.from(x.slice(x.indexOf('-')+1),'base64').toString('hex')}))}:{})});
 }
 for(const [name,version] of Object.entries({chromium:runtime.chrome,node:runtime.node,v8:runtime.v8}))if(version)seen.set(name,{type:'platform',name,version,'bom-ref':name+'@'+version,scope:'required',description:'Included in Electron '+lock.packages['node_modules/electron'].version});
 return document(pkg.name,pkg.version,[...seen.values()].sort(byRef));
}
function engine(){
 const version=/\[workspace\.package\][\s\S]*?version = "([^"]+)"/.exec(read('engine/Cargo.toml'))[1],list=[];
 for(const block of read('engine/Cargo.lock').split('[[package]]').slice(1)){
  const get=k=>(new RegExp('^'+k+' = "([^"]+)"','m').exec(block)||[])[1],name=get('name');
  if(!get('source'))continue; // Our own crates.
  const purl='pkg:cargo/'+name+'@'+get('version');
  list.push({type:'library',name,version:get('version'),'bom-ref':purl,purl,scope:'required',...(get('checksum')?{hashes:[{alg:'SHA-256',content:get('checksum')}]}:{})});
 }
 return document('anvil',version,list.sort(byRef));
}
module.exports={browser,engine};
if(require.main===module){
 const out=path.resolve(process.argv.slice(2).find(a=>!a.startsWith('--'))||path.join(root,'artifacts','sbom'));fs.mkdirSync(out,{recursive:true});
 let runtime={};
 // The child prints three versions. It gets no tokens or settings from this process.
 const env={ELECTRON_RUN_AS_NODE:'1'};for(const k of ['PATH','HOME','SystemRoot','TEMP','TMP'])if(process.env[k])env[k]=process.env[k];
 try{runtime=JSON.parse(execFileSync(require('electron'),['-p','JSON.stringify(process.versions)'],{encoding:'utf8',env}));}
 catch(e){
  console.error('The Chromium, Node and V8 versions could not be read from Electron. '+e.message);
  if(!process.argv.includes('--without-runtime')){console.error('Nothing was written. Use --without-runtime for a list that leaves them out.');process.exit(1);}
 }
 for(const [file,doc] of [['quorum-browser.cdx.json',browser(runtime)],['anvil.cdx.json',engine()]]){
  const text=JSON.stringify(doc,null,1)+'\n';fs.writeFileSync(path.join(out,file),text);
  console.log(file+'  '+doc.components.length+' parts  sha256 '+sha(text));
 }
}
