'use strict';
const t=require('node:test'),assert=require('node:assert/strict'),fs=require('node:fs'),os=require('node:os'),path=require('node:path'),crypto=require('node:crypto');
const {base,decision,management,verifyGrant}=require('../app/lib/policy.cjs'),{accept,discover,keysFor,machineFolders}=require('../app/lib/managed.cjs');
const {Audit,verify}=require('../app/lib/audit.cjs'),{ActivityExport,checkCopy}=require('../app/lib/siem.cjs');
const posix={skip:process.platform==='win32'&&'file ownership is not read on Windows'},me=process.getuid?.()??0;
const tmp=()=>{const d=fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(),'qb-managed-')));fs.chmodSync(d,0o755);return d;};
const pair=()=>crypto.generateKeyPairSync('ed25519'),pem=k=>k.export({type:'spki',format:'pem'});
const g=(more={})=>({...base,product:'Quorum Browser',version:1,workspace:'qa',issued:1,expires:Date.now()+3600000,connector:'a'.repeat(64),allow:['erp.example.test'],...more});
const sign=(g,k)=>{const body=JSON.stringify(g);return JSON.stringify({body,signature:crypto.sign(null,Buffer.from(body),k.privateKey).toString('base64')});};
// A machine folder as an installer would leave it: company folder, policy folder, files.
function folder(files){const dir=path.join(tmp(),'QuorumProof','Browser');fs.mkdirSync(dir,{recursive:true,mode:0o755});for(const [n,v] of Object.entries(files))fs.writeFileSync(path.join(dir,n),v,{mode:0o644});return dir;}

t('the machine folder decides, not the command line',()=>{
 assert.deepEqual(machineFolders('darwin',{}),['/Library/Application Support/QuorumProof/Browser']);assert.deepEqual(machineFolders('linux',{}),['/etc/quorumproof/browser']);
 assert.deepEqual(machineFolders('win32',{ProgramData:'D:\\Elsewhere'}),['C:\\ProgramData\\QuorumProof\\Browser','D:\\Elsewhere\\QuorumProof\\Browser']);
 const dir=folder({}),none=path.join(dir,'..','absent');
 assert.equal(discover({folders:[none]}),null);assert.deepEqual(discover({folders:[none],flag:true,personal:'/p'}),{dir:'/p',machine:false});
 for(const flag of [true,false])assert.equal(discover({folders:[none,dir],flag,personal:'/p'}).dir,dir);
});
t('a managed computer without a usable policy does not fall back to personal browsing',posix,()=>{
 const ours=pair(),k=pair(),place=files=>({dir:folder(files),machine:true,owner:me}),fails=(p,words)=>assert.throws(()=>keysFor(p,pem(ours.publicKey)),words);
 fails(place({}),/policy is missing/);fails({...place({'grant.json':'{}'}),unreadable:true},/cannot be read/);
 const open=place({'grant.json':'{}'});fs.chmodSync(open.dir,0o777);fails(open,/changed by other users/);
 const loose=place({'grant.json':'{}'});fs.chmodSync(path.join(loose.dir,'grant.json'),0o666);fails(loose,/changed by other users/);
 fails({...place({'grant.json':'{}'}),owner:me+1},/changed by other users/);
 const linked=place({real:'{}'});fs.symlinkSync(path.join(linked.dir,'real'),path.join(linked.dir,'grant.json'));fails(linked,/changed by other users/);
 for(const bad of ['','not a key',pem(crypto.generateKeyPairSync('rsa',{modulusLength:2048}).publicKey),k.privateKey.export({type:'pkcs8',format:'pem'}),pem(k.publicKey)+k.privateKey.export({type:'pkcs8',format:'pem'}),pem(k.publicKey).repeat(5)])fails(place({'grant.json':'{}','management.pub':bad}),/not a usable Ed25519/);
});
t("a company's own key replaces ours, and only from the machine folder",posix,()=>{
 const ours=pair(),theirs=pair(),next=pair(),built=pem(ours.publicKey);
 const own=keysFor({dir:folder({'grant.json':'{}','management.pub':pem(theirs.publicKey)}),machine:true,owner:me},built);
 assert.ok(own.own);assert.ok(verifyGrant(sign(g(),theirs),own.keys));assert.throws(()=>verifyGrant(sign(g(),ours),own.keys),/Unverified/);
 // Two keys while one is being replaced.
 const both=keysFor({dir:folder({'grant.json':'{}','management.pub':pem(theirs.publicKey)+pem(next.publicKey)}),machine:true,owner:me},built);
 assert.notEqual(verifyGrant(sign(g(),theirs),both.keys).signer,verifyGrant(sign(g(),next),both.keys).signer);
 // A key a user drops into their own folder changes nothing.
 const user=keysFor({dir:folder({'grant.json':'{}','management.pub':pem(theirs.publicKey)}),machine:false},built);
 assert.equal(user.own,false);assert.throws(()=>verifyGrant(sign(g(),theirs),user.keys),/Unverified/);assert.ok(verifyGrant(sign(g(),ours),user.keys));
});
t('a policy version never goes back',()=>{
 const k=pair(),file=path.join(tmp(),'policy-version.json'),p=(v,more={})=>verifyGrant(sign(g({...(v?{policyVersion:v}:{}),...more}),k),k.publicKey),expires=Date.now()+7200000;
 accept(p(0),file);accept(p(0,{workspace:'legacy'}),file);
 const five=p(5,{expires});accept(five,file);accept(five,file);
 for(const [old,words] of [[p(4),/older than the one/],[p(0),/older than the one/],[p(5,{expires,shields:false}),/Two different policies/],[p(4,{workspace:'another'}),/older than the one/]])assert.throws(()=>accept(old,file),words);
 accept(p(6),file);assert.throws(()=>accept(five,file),/version 6 was in force/);
 // Deleting the file does not help while the activity log remembers.
 const log=path.join(tmp(),'activity.jsonl'),a=new Audit(log),six=p(6,{expires});a.add('policy.accepted','version 6 digest '+six.digest);a.add('navigation','allowed');
 const seen=new Audit(log).policy;assert.deepEqual(seen,{version:6,digest:six.digest});
 const clean=path.join(tmp(),'policy-version.json');assert.throws(()=>accept(five,clean,seen),/older than the one/);accept(six,clean,seen);accept(p(7),clean,seen);
 for(const bad of ['','{}','{"version":-1,"digest":"x"}','[]']){fs.writeFileSync(file,bad);assert.throws(()=>accept(p(9),file),/damaged/);}
 for(const v of [0,-1,1.5,'7',null])assert.throws(()=>verifyGrant(sign(g({policyVersion:v}),k),k.publicKey),/Invalid policy version/);
});
t('a newer policy in the folder is a restart, anything else is a stop',()=>{
 const k=pair(),dir=folder({'grant.json':sign(g({policyVersion:5}),k)}),file=path.join(dir,'grant.json'),active=management(dir,[k.publicKey]);
 assert.ok(active.live());assert.equal(active.renewed(),false);
 for(const [text,want] of [[sign(g({policyVersion:6}),k),true],[sign(g({policyVersion:4}),k),false],[sign(g({policyVersion:7}),pair()),false],[sign(g({policyVersion:7,expires:2}),k),false],['half a fi',false]]){fs.writeFileSync(file,text);assert.equal(active.live(),false);assert.equal(active.renewed(),want);}
 fs.writeFileSync(file,sign(g({policyVersion:9}),k));fs.writeFileSync(path.join(dir,'STOP'),'');assert.equal(active.renewed(),false);
});
t('a policy that asks for a control this browser lacks is refused',()=>{
 const k=pair(),v=more=>verifyGrant(sign(g(more),k),k.publicKey);
 assert.ok(v({requires:['method-rules','activity-export','named-checks','policy-version']}));
 for(const requires of [['screen-watermark'],'method-rules',[7]])assert.throws(()=>v({requires}),/newer version/);
 for(const e of [{},{outbox:false},{endpoint:'http://log.example.test'},{endpoint:'https://user:pw@log.example.test'},{endpoint:'https://log.example.test/?token=x'},{endpoint:'nowhere'},{outbox:true,maxBacklog:0},{outbox:true,maxDelaySeconds:1},{outbox:true,token:'x'},[],'yes'])assert.throws(()=>v({activityExport:e}),undefined,JSON.stringify(e));
 assert.deepEqual({...v({activityExport:{endpoint:'https://log.example.test/in',required:true}}).activityExport},{outbox:false,required:true,maxBacklog:1000,maxDelaySeconds:60,endpoint:'https://log.example.test/in'});
});
const wait=ms=>new Promise(r=>setTimeout(r,ms));
function rig(config,send){const dir=tmp(),log=path.join(dir,'activity.jsonl'),audit=new Audit(log);return {dir,log,audit,open:()=>new ActivityExport({config:{outbox:false,required:true,maxBacklog:3,maxDelaySeconds:60,endpoint:'https://log.example.test/in',...config},log,dir,send})};}
t('the copy carries sequence, time, action, hashed site and chain head, and nothing else',async()=>{
 const got=[],r=rig({},async b=>{got.push(b);});
 const x=r.open();
 x.push(r.audit.add('navigation','allowed','https://erp.example.test'));x.push(r.audit.add('blocked','Outside allowed sites','https://secret-supplier.example'));x.push(r.audit.add('runtime.verified','j-private-job-42'));
 assert.ok(await x.flush(2000));
 const text=got.join(''),lines=text.trim().split('\n').map(l=>JSON.parse(l));
 assert.deepEqual(lines.map(l=>l.seq),[1,2,3]);assert.equal(lines[2].head,r.audit.head);assert.equal(lines[0].origin_sha256,crypto.createHash('sha256').update('https://erp.example.test').digest('hex'));
 for(const l of lines)assert.deepEqual(Object.keys(l),['v','stream','seq','ts','action','origin_sha256','head']);
 for(const s of ['erp.example.test','secret-supplier','Outside','private-job','allowed'])assert.ok(!text.includes(s),s);
 assert.deepEqual(checkCopy(text,fs.readFileSync(r.log,'utf8')),{records:3,wrong:[]});
});
t('a required copy that stops, stops the browser, and nothing is lost when it returns',async()=>{
 let up=false;const got=[],r=rig({},async b=>{if(!up)throw Error('down');got.push(b);});
 const x=r.open();for(let i=0;i<3;i++)x.push(r.audit.add('navigation','allowed'));
 await wait(5);assert.equal(x.mustStop,false);assert.equal(await x.flush(30),false);
 x.push(r.audit.add('navigation','allowed'));assert.equal(x.mustStop,true,'four waiting, three allowed');
 const again=r.open();assert.equal(again.queue.length,4,'a restart picks up what was never received');up=true;assert.ok(await again.flush(3000));
 assert.deepEqual(got.join('').trim().split('\n').map(l=>JSON.parse(l).seq),[1,2,3,4]);assert.equal(again.mustStop,false);
 const third=r.open();assert.equal(third.queue.length,0);
 // Too old counts as well as too many. Optional export never stops anything.
 let clock=0;const slow=new ActivityExport({config:{required:true,maxBacklog:99,maxDelaySeconds:60,endpoint:'https://x.test/'},log:r.log,dir:tmp(),send:async()=>{throw Error('down');},now:()=>clock});
 assert.equal(slow.mustStop,false);clock=61000;assert.equal(slow.mustStop,true);slow.config={...slow.config,required:false};assert.equal(slow.mustStop,false);assert.equal(slow.behind,true);
});
t('a rewritten local log no longer matches the copy',async()=>{
 const got=[],r=rig({outbox:true},async b=>{got.push(b);}),x=r.open();
 for(const s of ['a','b','c'])x.push(r.audit.add('navigation','allowed','https://'+s+'.example.test'));
 assert.ok(await x.flush(2000));assert.equal(fs.readFileSync(path.join(r.dir,'activity-outbox.ndjson'),'utf8'),got.join(''));
 // Someone with full access removes the second visit and rebuilds a perfect chain.
 const forged=path.join(tmp(),'activity.jsonl'),f=new Audit(forged);f.add('navigation','allowed','https://a.example.test');f.add('navigation','allowed','https://c.example.test');f.add('navigation','allowed','https://c.example.test');
 assert.ok(f.check());assert.equal(verify(fs.readFileSync(forged,'utf8')).seq,3,'the forged log is valid on its own');
 assert.equal(checkCopy(got.join(''),fs.readFileSync(forged,'utf8')).wrong.length,3);
 fs.copyFileSync(forged,r.log);assert.throws(()=>r.open(),/does not match what was already sent/);
 // Cutting off the end is not the same as starting a new log.
 const cut=rig({},async()=>{}),c=cut.open();for(let i=0;i<4;i++)c.push(cut.audit.add('navigation','allowed'));assert.ok(await c.flush(2000));
 const lines=fs.readFileSync(cut.log,'utf8').split('\n');
 for(const keep of [1,2,3]){fs.writeFileSync(cut.log,lines.slice(0,keep).join('\n')+'\n');assert.throws(()=>cut.open(),/shorter than what was already sent/,String(keep));}
 fs.rmSync(cut.log);const next=new Audit(cut.log);next.add('navigation','allowed','https://new.example.test');assert.notEqual(cut.open().kept.stream,c.kept.stream,'an archived log starts a new stream');
 fs.writeFileSync(r.log,'');const fresh=r.open();assert.notEqual(fresh.kept.stream,x.kept.stream);
 fs.writeFileSync(path.join(r.dir,'activity-export.json'),'{');assert.throws(()=>r.open(),/damaged/);
});
t('site rules from a managed policy still apply',()=>{const k=pair(),p=verifyGrant(sign(g({policyVersion:3}),k),k.publicKey);assert.equal(decision('https://erp.example.test/',p),'');assert.equal(decision('https://other.example/',p),'Outside allowed sites');});
t('an administrator can sign, check and audit with one script',posix,()=>{
 const {spawnSync}=require('node:child_process'),{execFileSync}=require('node:child_process'),dir=tmp(),f=n=>path.join(dir,n),run=(...a)=>spawnSync(process.execPath,[path.join(__dirname,'..','scripts','admin.cjs'),...a],{encoding:'utf8'});
 execFileSync('openssl',['genpkey','-algorithm','ed25519','-out',f('key.pem')]);execFileSync('openssl',['pkey','-in',f('key.pem'),'-pubout','-out',f('management.pub')]);
 fs.writeFileSync(f('policy.json'),JSON.stringify({...base,policyVersion:3,workspace:'finance',expires:Date.now()+86400000,allow:['erp.example.test'],checks:{}}));
 const made=run('sign',f('policy.json'),f('key.pem'));assert.equal(made.status,0,made.stderr);assert.match(made.stderr,/Signed version 3 for finance/);fs.writeFileSync(f('grant.json'),made.stdout);
 assert.match(run('policy',f('grant.json'),f('management.pub')).stdout,/^PASS  Version 3 for finance/);
 fs.writeFileSync(f('grant.json'),made.stdout.replace('finance','payroll'));assert.equal(run('policy',f('grant.json'),f('management.pub')).status,1);
 fs.writeFileSync(f('policy.json'),JSON.stringify({...base,workspace:'finance',allow:[]}));assert.equal(run('sign',f('policy.json'),f('key.pem')).stdout,'','a policy that would not load is never signed');
 const a=new Audit(f('activity.jsonl'));fs.writeFileSync(f('copy.ndjson'),require('../app/lib/siem.cjs').line('s',a.add('navigation','allowed'))+'\n');
 assert.match(run('log',f('copy.ndjson'),f('activity.jsonl')).stdout,/^PASS  All 1 records/);fs.writeFileSync(f('activity.jsonl'),'');assert.equal(run('log',f('copy.ndjson'),f('activity.jsonl')).status,1);
 assert.equal(run().status,2);assert.equal(run('constructor','a','b').status,2);
});
