const t=require('node:test'),assert=require('node:assert/strict');
const p=require('../app/lib/policy.cjs'),{Audit,verify}=require('../app/lib/audit.cjs'),{compare}=require('../app/lib/compare.cjs');
const fs=require('node:fs'),os=require('node:os'),path=require('node:path'),crypto=require('node:crypto');
const tmp=()=>fs.mkdtempSync(path.join(os.tmpdir(),'qb-tests-'));
t('address and search are distinct',()=>{
 assert.equal(p.destination('quorumproof.com'),'https://quorumproof.com/');
 assert.equal(p.destination('one + two'),'https://duckduckgo.com/?q=one%20%2B%20two');
 assert.equal(p.destination('example.com:8080/test'),'https://example.com:8080/test');
 for(const x of ['file:///tmp/','data:text/plain,x','javascript:void(0)','http://test@example.org','//example.org',''])assert.throws(()=>p.destination(x));
 assert.equal(p.historyURL('https://example.com/news?p=4#one'),'https://example.com/news');
});
t('rules apply at the host boundary and to writes',()=>{
 let rule={...p.base,allow:['example.org'],block:['skip.example.org'],readOnly:true};
 assert.equal(p.decision('https://sub.example.org',rule),'');
 for(const x of ['https://wrongexample.org','https://skip.example.org','https://skip.example.org./','http://example.org','file:///','https://example.org.invalid'])assert.ok(p.decision(x,rule));
 assert.ok(p.decision('https://example.org/api',rule,{method:'POST'}));assert.ok(p.decision('wss://example.org',rule));
 assert.ok(p.decision('https://doubleclick.net/frame',p.base));
 assert.deepEqual(p.parseList('example.org,EXAMPLE.ORG\none.test'),['example.org','one.test']);
 assert.throws(()=>p.parseList('invalid:/'));
});
t('managed policy signature, expiration and stop',()=>{
 const keys=crypto.generateKeyPairSync('ed25519');
 const sign=g=>{const body=JSON.stringify(g);return JSON.stringify({body,signature:crypto.sign(null,Buffer.from(body),keys.privateKey).toString('base64')});};
 const g={...p.base,product:'Quorum Browser',version:1,workspace:'qa',issued:1,expires:Date.now()+360000,connector:'a'.repeat(64),allow:['example.org']};
 const dir=tmp(),f=path.join(dir,'grant.json');fs.writeFileSync(f,sign(g));
 const active=p.management(dir,keys.publicKey);
 assert.ok(active.live());assert.throws(()=>p.verifyGrant(sign(g).replace('qa','qa2'),keys.publicKey));
 assert.throws(()=>p.verifyGrant(sign({...g,expires:1}),keys.publicKey));
 assert.throws(()=>p.verifyGrant(sign({...g,allow:[]}),keys.publicKey));
 fs.writeFileSync(path.join(dir,'STOP'),'');assert.equal(active.live(),false);
 fs.unlinkSync(path.join(dir,'STOP'));assert.equal(active.live(),false);
 const next=p.management(dir,keys.publicKey);fs.writeFileSync(f,sign({...g,workspace:'two'}));assert.equal(next.live(),false);
});
t('audit detects incomplete and changed records and remembers its running tip',()=>{
 const f=path.join(tmp(),'qa.jsonl'),a=new Audit(f);a.add('navigation','allowed','https://example.org');a.add('check','passed');
 assert.ok(a.check());let data=fs.readFileSync(f,'utf8');
 assert(!data.includes('example.org'));assert.throws(()=>verify(data.slice(0,-2)));assert.throws(()=>verify(data.replace('passed','bad')));
 fs.writeFileSync(f,data.split('\n')[0]+'\n');assert.equal(a.check(),false);assert.throws(()=>a.add('x'));
});
t('two-pane comparison retains duplicates and order',()=>{
 assert.deepEqual(compare('one\none','one').left,['one']);assert.equal(compare('a\nb','b\na').same,false);
 assert.equal(compare('one  two','  one two').same,true);assert.equal(compare('one','two').added,1);
});
t('long paths cannot break a future launch and oversized profiles are archived',()=>{
 const read=require('../app/lib/profile.cjs'),dir=tmp(),file=path.join(dir,'desk.json');
 assert.equal(p.historyURL('https://example.org/'+'a'.repeat(4096)),null);
 const state=read(dir);state.save();
 const original=fs.readFileSync(file,'utf8');state.marks=[{title:'x'.repeat(5300000),url:'https://example.org/'}];
 assert.throws(()=>state.save());assert.equal(fs.readFileSync(file,'utf8'),original);
 fs.writeFileSync(file,JSON.stringify(state));
 const restored=read(dir);
 assert.ok(restored.recovered);assert.equal(restored.marks.length,0);
 assert.ok(fs.readdirSync(dir).some(x=>x.startsWith('desk.json.oversize-')));
 restored.save();assert.ok(!read(dir).recovered);
});
