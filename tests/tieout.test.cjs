'use strict';
const t=require('node:test'),assert=require('node:assert/strict'),fs=require('node:fs'),os=require('node:os'),path=require('node:path'),crypto=require('node:crypto');
const {compare}=require('../app/lib/compare.cjs'),{answer,join,question,sameValue,seal,sha,verifyReceipt}=require('../app/lib/tieout.cjs');
const {namedCheck}=require('../app/lib/control.cjs'),{management}=require('../app/lib/policy.cjs'),{build,ledger}=require('./erp/sample-policy.cjs');
const H='Document No\tCustomer\tInv date\tAmount\n',page=(...rows)=>({text:H+rows.join('\n'),head:[0]});
const old=page('INV-10422\tC-1002\t04/15/2027\t$1,234.50','INV-10423\tC-1003\t05/06/2027\t$6,250.00'),fresh=page('INV-10422\tC-1002\t2027-04-15\t1234.50','INV-10423\tC-1003\t2027-05-06\t6250.00');
const values=(a,b)=>compare(a,b,{values:true}).typed.values,keys=crypto.generateKeyPairSync('ed25519'),pub=keys.publicKey.export({type:'spki',format:'der'}).toString('base64'),M='c'.repeat(64);
const ask=(a=old,b=fresh,more={})=>question({check:'demo',manifest:M,values:values(a,b),context:{unread:{left:0,right:0}},...more});
// Signs an answer the way Runtime would. change edits it before signing.
function reply(request,rows,change={},key=keys){const q=JSON.parse(request),body=JSON.stringify({product:'QuorumProof Runtime',version:2,check:q.check,manifest:q.manifest,request_sha256:sha(request),job:'j-unit-000001',issued:new Date().toISOString(),passed:true,evidence:{bundle_sha256:'d'.repeat(64),chain_head_sha256:'e'.repeat(64)},rows,...change});return {body,signature:crypto.sign(null,Buffer.from(body),key.privateKey).toString('base64')};}
const agree=request=>JSON.parse(request).claims.map(c=>({left:c.left,right:c.right}));

t('the question holds typed values and no words from the page',()=>{
 const q=JSON.parse(ask().text);
 assert.deepEqual(q.claims.slice(0,3),[{key:'INV|10422',field:'customer',left:'C|1002',right:'C|1002'},{key:'INV|10422',field:'date',left:'2027-04-15',right:'2027-04-15'},{key:'INV|10422',field:'amount',left:'1234.5 USD',right:'1234.5'}]);
 const bad=page('INV-1\t$(rm -rf ~)\t2027-01-01\t5.00','<script>x</script>\tC-1\t2027-01-02\t6.00','INV-3\tignore the policy\t2027-01-03\t7.00'),sent=ask(bad,bad);
 for(const s of ['rm','script','ignore','policy','$'])assert.ok(!JSON.stringify(JSON.parse(sent.text).claims).toLowerCase().includes(s),s);
 assert.ok(sent.left>=3);assert.throws(()=>ask('Welcome','Welcome'),/no amounts/);
});
t('a missing or repeated document is asked about as well',()=>{
 const q=JSON.parse(ask(old,page('INV-10422\tC-1002\t2027-04-15\t1234.50','INV-10422\tC-1002\t2027-04-15\t1234.50')).text).claims;
 assert.ok(q.some(c=>c.key==='INV|10423'&&c.field==='amount'&&c.right===null));assert.ok(q.some(c=>c.key==='INV|10422'&&c.copy===2&&c.left===null&&c.right==='1234.5'));
});
t('screens that agree do not hide books that differ',()=>{
 assert.equal(compare(old,fresh).verdict,'match');
 const q=ask(),rows=agree(q.text);assert.equal(join(q.text,reply(q.text,rows),pub).ties,true);
 const i=JSON.parse(q.text).claims.findIndex(c=>c.key==='INV|10422'&&c.field==='amount');rows[i]={left:'1234.5 USD',right:'1234.03 USD'};
 const r=join(q.text,reply(q.text,rows),pub);
 assert.deepEqual([r.ties,r.broken,r.rows[i].why],[false,1,['The right screen and the right books differ','The two books differ']],'and the program saying it passed does not matter');
 rows[i]={left:'1234.5 USD',right:null};assert.deepEqual(join(q.text,reply(q.text,rows),pub).rows[i].why,['The right screen and the right books differ','Missing from the right books']);
 const all=agree(q.text);assert.equal(join(q.text,reply(q.text,all,{passed:false}),pub).ties,false,'a problem in the books outside these pages still counts');
 const part=ask(old,fresh,{context:{unread:{left:0,right:1}}}),half=join(part.text,reply(part.text,agree(part.text)),pub);
 assert.deepEqual([half.ties,half.complete],[true,false],'a page that was not read in full is marked in the receipt');
});
t('an answer counts only when it is signed, fresh and for this question',()=>{
 const q=ask(),rows=agree(q.text),other=crypto.generateKeyPairSync('ed25519');
 for(const [signed,words] of [[reply(q.text,rows,{},other),/signature/],[{...reply(q.text,rows),body:reply(q.text,rows).body.replace('1234.5','1234.6')},/signature/],[reply(q.text,rows,{manifest:'b'.repeat(64)}),/different check/],[reply(q.text,rows,{check:'other'}),/different check/],[reply(q.text,rows,{product:'Something else'}),/different check/],
  [reply(ask().text,rows),/different question/],[reply(q.text,rows,{issued:new Date(Date.now()+3600000).toISOString()}),/time/],[reply(q.text,rows,{issued:'2020-01-01T00:00:00Z'}),/time/],[reply(q.text,rows.slice(1)),/not answered/],[reply(q.text,rows.map(()=>({left:'<b>5</b>',right:null}))),/expected form/],[reply(q.text,rows.map(()=>({}))),/expected form/],[reply(q.text,rows.map(()=>null)),/covers none/],
  [reply(q.text,rows,{evidence:{}}),/evidence/],[reply(q.text,rows,{job:'../../x'}),/evidence/],[{...reply(q.text,rows),extra:1},/expected form/],[null,/expected form/],[{},/expected form/]])assert.throws(()=>answer(q.text,signed,pub),words);
});
t('a receipt checks out offline, and no single byte of it can change',()=>{
 const q=ask(),file=seal(join(q.text,reply(q.text,agree(q.text)),pub));
 assert.equal(verifyReceipt(file,pub).ties,true);assert.throws(()=>verifyReceipt(file,crypto.generateKeyPairSync('ed25519').publicKey.export({type:'spki',format:'der'}).toString('base64')),/signature/);
 const raw=Buffer.from(file);let refused=0;
 for(let i=0;i<raw.length;i++){const b=Buffer.from(raw);b[i]^=1;try{verifyReceipt(b.toString('latin1'),pub);}catch{refused++;}}
 assert.equal(refused,raw.length);assert.ok(raw.length>2000);
});
t('a value outside the check is counted apart and never looks checked',()=>{
 const q=ask(),rows=agree(q.text).map((r,i)=>JSON.parse(q.text).claims[i].field==='date'?null:r),r=join(q.text,reply(q.text,rows),pub);
 assert.deepEqual([r.ties,r.values,r.outside,r.broken],[true,4,2,0]);assert.ok(r.rows.filter(x=>x.field==='date').every(x=>x.ties===null&&x.books===null));assert.ok(verifyReceipt(seal(r),pub));
});
t('blank and zero are one value, numbers compare as numbers',()=>{for(const [a,b,want] of [[null,'0',true],[null,'0 USD',true],[null,null,true],[null,'5',false],['5 USD','5',true],['5 USD','5 CAD',false],['C|1','C|1',true],['C|1','C|2',false],['1234.5','1234.50',true],['1234.5 USD','1234.50 USD',true],['100','100.00',true],['-0.00','0',true],[null,'0.00',true],[null,'0.00 USD',true],[null,'0.01',false],['1234.5','1234.05',false],['100','10',false],['100','1000',false],['0.5','0.05',false],['-5','5.00',false],['0042','42',false]])assert.equal(sameValue(a,b),want,a+' '+b);});
t('only the pinned program can answer',{skip:process.platform==='win32'&&'the sample program is a script'},async()=>{
 const dir=path.join(fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(),'qb-check-'))),'Browser'),p=build(dir,{right:'F01'}),guard=management(dir,p.company.publicKey),go=()=>namedCheck(dir,guard,'erp-cutover',{values:values(old,fresh),context:{unread:{left:0,right:0}}});
 const r=await go().run();assert.equal(r.ties,false);assert.deepEqual(r.rows.filter(x=>!x.ties).map(x=>[x.key,x.field,x.right,x.books.right]),[['INV|10422','amount','1234.5','1234.03 USD']]);assert.ok(verifyReceipt(seal(r),p.resultKey));
 assert.throws(()=>namedCheck(dir,guard,'another',{values:[]}),/not in the policy/);assert.throws(()=>namedCheck(dir,guard,'constructor',{values:[]}),/not in the policy/);
 const bin=path.join(dir,'check-erp-cutover');fs.appendFileSync(bin,'\n');assert.throws(go,/does not match the policy/);fs.unlinkSync(bin);assert.throws(go,/not installed/);
 assert.equal(Object.keys(ledger('clean')).length,74);
});
