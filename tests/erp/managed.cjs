'use strict';
// One command: npm run managed. Sets up a made-up company policy folder and a log
// system on this machine, then runs the browser through what an administrator would
// try: a normal day, a rollback, a missing policy, a stop file, a dead log system.
// A second argument names a folder with another check program to use for the books.
const {spawn,execFileSync}=require('node:child_process'),https=require('node:https'),crypto=require('node:crypto'),fs=require('node:fs'),os=require('node:os'),path=require('node:path');
const {build}=require('./sample-policy.cjs'),{checkCopy}=require('../../app/lib/siem.cjs'),{verifyReceipt}=require('../../app/lib/tieout.cjs');
const root=path.join(__dirname,'..','..'),sampleRerun=process.argv[3]==='--sample-rerun';
if(process.argv.length>4||process.argv[2]==='--sample-rerun'){
 console.error('Usage: node tests/erp/managed.cjs [output-dir [program-dir | --sample-rerun]]');
 process.exit(2);
}
const out=path.resolve(process.argv[2]||path.join(root,'artifacts','managed'));
if(sampleRerun){
 if(!process.argv[2]||fs.existsSync(out)){
  console.error('Use a new output folder for the sample rerun.');
  process.exit(2);
 }
 fs.mkdirSync(path.dirname(out),{recursive:true});
 fs.mkdirSync(out,{recursive:false,mode:0o700});
}else fs.mkdirSync(out,{recursive:true});
const work=fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(),'qb-managed-suite-'))),began=Date.now();
const key=path.join(work,'tls.key'),cert=path.join(work,'tls.crt');
execFileSync('openssl',['req','-x509','-newkey','rsa:2048','-nodes','-keyout',key,'-out',cert,'-days','2','-subj','/CN=127.0.0.1','-addext','subjectAltName=IP:127.0.0.1'],{stdio:'ignore'});
const fingerprint='sha256/'+crypto.createHash('sha256').update(new crypto.X509Certificate(fs.readFileSync(cert)).raw).digest('base64');
// A log system that keeps what it receives.
const collectors=new Set();
const collector=()=>new Promise(done=>{
 const got=[],heads=[],s=https.createServer({key:fs.readFileSync(key),cert:fs.readFileSync(cert)},(q,r)=>{
  let b='';q.on('data',x=>{b+=x;});q.on('end',()=>{if(q.url==='/moved'){r.writeHead(307,{Location:'/in'});r.end();return;}got.push(b);heads.push(q.headers);r.writeHead(204);r.end();});
 });
 collectors.add(s);
 s.on('close',()=>collectors.delete(s));
 s.listen(0,'127.0.0.1',()=>done({got,heads,url:'https://127.0.0.1:'+s.address().port,stop(){s.closeAllConnections();s.close();}}));
});
function browser(name,rig,on={}){
 return new Promise(done=>{
  const file=path.join(work,name+'.json');fs.writeFileSync(file,JSON.stringify({scenario:name,key,cert,fingerprint,out,...rig}));
  const child=spawn(require('electron'),['.','--qb-self-test','--qb-managed-suite'],{cwd:root,env:{...process.env,TMPDIR:work,TEMP:work,TMP:work,QB_RIG:file}});
  let text='',log='';let t=setTimeout(()=>{child.kill('SIGKILL');t=setTimeout(()=>{child.stdout?.destroy();child.stderr?.destroy();},3000);},40000);
  child.stdout.on('data',b=>{text+=b;if(text.includes('READY')&&on.ready){const f=on.ready;on.ready=null;f();}});child.stderr.on('data',b=>{log+=b;});
  child.on('close',code=>{clearTimeout(t);const line=text.split('\n').find(l=>l.startsWith('{"ok"'));done({code,result:line?JSON.parse(line):null,refused:(/START REFUSED (.*)/.exec(log)||[])[1]||'',log:log.split('\n').filter(l=>/SELFTEST|Error/.test(l)).slice(0,4).join(' ')});});
 });
}
const folder=(name,more,opts)=>{const p=build(path.join(work,name,'QuorumProof','Browser'),opts),data=path.join(work,name,'data');fs.mkdirSync(data,{recursive:true,mode:0o700});if(more)p.issue(more);return {p,data,rig:{policy:p.dir,data}};};
// Four browsers at a time, so a small machine keeps up.
const four=async jobs=>{const out=[];let next=0;await Promise.all(Array.from({length:4},async()=>{while(next<jobs.length){const i=next++;out[i]=await jobs[i]();}}));return out;};
const checks=[],say=(ok,name,detail='')=>{checks.push({ok:!!ok,name,...(ok?{}:{detail})});console.log((ok?'PASS  ':'FAIL  ')+name+(ok||!detail?'':'  '+(typeof detail==='string'?detail:JSON.stringify(detail)).slice(0,600)));};
(async()=>{
 // A normal day under a company policy.
 const logs=await collector(),day=folder('work',{},{right:'F01+F02',from:!sampleRerun&&process.argv[3]?path.resolve(process.argv[3]):'',counted:sampleRerun}),exporting={activityExport:{endpoint:logs.url+'/in',outbox:true,required:true}};
 day.p.issue(exporting);const next=path.join(work,'version-8.json');
 {const held=fs.readFileSync(path.join(day.p.dir,'grant.json'));day.p.issue({...exporting,policyVersion:8});fs.copyFileSync(path.join(day.p.dir,'grant.json'),next);fs.writeFileSync(path.join(day.p.dir,'grant.json'),held);}
 const main=await browser('work',{...day.rig,next,picture:true,sampleRerun}),f=main.result?.facts||{};
 console.log('A normal day');
 say(main.code===0&&main.result?.ok,'The browser ran the whole day and closed cleanly',main);
 say(f.managed&&f.machine&&f.flag===false,'The machine folder turns management on without a command line switch',f);
 say(f.ownKey&&f.version===7,'The policy is signed with the company key, not ours',f);
 say(f.privateTabs===0&&f.stillReadOnly===true,'Private tabs are off and the person cannot loosen the rules',f);
 say(f.screens?.verdict==='match'&&f.screens.differences===0,'Both screens agree on '+f.screens?.values+' values',f.screens);
 say(f.books?.ties===false&&f.books.complete&&JSON.stringify(f.books.broken?.map(b=>b.slice(0,2)))==='[["INV|10422","amount"],["INV|10424","customer"],["","total amount"],["","open total"]]','The books behind the new screen are 47 cents short and name a customer that does not exist, and the check says so',f.books);
 let receipt=null;try{receipt=verifyReceipt(fs.readFileSync(path.join(out,'receipt.json'),'utf8'),day.p.resultKey);}catch(e){receipt=e.message;}
 say(receipt?.schema,'The receipt checks out offline with only the public key',receipt);
 if(sampleRerun){
  const {make,seal,check}=require('../../app/lib/rerun.cjs');
  const read=name=>fs.readFileSync(path.join(out,name),'utf8');
  const from=read('receipt.json'),to=read('receipt-clean.json'),control=read('receipt-control.json');
  const key=day.p.resultKey,report=seal(make(from,to,key));
  const clean=check(from,to,key,report);
  say(clean.answer==='PASS'&&clean.comparable&&clean.from.checks_total===74&&clean.to.checks_total===74&&
   clean.from.checks_passed===70&&clean.to.checks_passed===74&&clean.counts.cleared===4,
   'The same 74 ledger checks run twice. Four open values clear.');
  const previous=[{from,to,report}],again=seal(make(to,control,key,previous));
  const regressed=check(to,control,key,again,previous);
  say(regressed.answer==='HOLD'&&regressed.comparable&&regressed.counts.new===4&&regressed.to.checks_passed===70,
   'Restoring the faulty fixture opens all four differences again.');
  fs.writeFileSync(path.join(out,'rerun.json'),report,{flag:'wx',mode:0o600});
  fs.writeFileSync(path.join(out,'control-rerun.json'),again,{flag:'wx',mode:0o600});
 }
 say(f.stopped?.includes('Request body holds a write')&&f.wrote===0,'Hidden writes are stopped and none reached the server',f);
 say(f.swappedProgramRan===false&&f.looseProgramRan!==true,'A check program that was swapped, or that others can change, does not run',f);
 say(f.restarted,'A newer signed policy restarts the browser instead of stopping it',f);
 const copy=logs.got.join(''),local=fs.readFileSync(path.join(day.data,'activity.jsonl'),'utf8'),same=checkCopy(copy,local),fields=[...new Set(copy.split('\n').filter(Boolean).flatMap(l=>Object.keys(JSON.parse(l))))].join(' ');
 say(f.log&&same.records>=f.records&&!same.wrong.length,'The company log system holds '+same.records+' records and all match the local log',same);
 say(fields==='v stream seq ts action origin_sha256 head'&&!/127\.0\.0\.1|INV|allowed|legacy|j-sample/.test(copy)&&logs.heads.every(h=>!h.cookie&&!h.authorization&&!h.referer),'Only hashes, times and action names left the computer',fields);
 say(fs.readFileSync(path.join(day.data,'activity-outbox.ndjson'),'utf8').startsWith(copy.slice(0,2000)),'The local outbox holds the same lines');
 {const lines=local.trim().split('\n').map(l=>JSON.parse(l));lines[3].site='0'.repeat(64);say(checkCopy(copy,lines.map(l=>JSON.stringify({...l,digest:l.n===4?'f'.repeat(64):l.digest})).join('\n')).wrong[0]==='Record 4 was changed on the computer','A record edited afterwards no longer matches the copy');}
 fs.writeFileSync(path.join(out,'company-log.ndjson'),copy);fs.writeFileSync(path.join(out,'result-key.txt'),day.p.resultKey+'\n');
 // What should not work. Each one has its own folder, so several run together.
 console.log('\nWhat an administrator, or an attacker, would try');
 fs.copyFileSync(next,path.join(day.p.dir,'grant.json'));fs.writeFileSync(path.join(day.p.dir,'check-erp-cutover'),'');
 const back=folder('rollback'),none=folder('missing'),wrong=folder('other-key'),down=folder('log-down'),moved=folder('log-moved'),halt=folder('stop-file'),dies=await collector(),lost=folder('log-dies',{activityExport:{endpoint:dies.url+'/in',required:true,maxBacklog:3}}),open=folder('loose');
 fs.copyFileSync(path.join(day.data,'policy-version.json'),path.join(back.data,'policy-version.json'));fs.unlinkSync(path.join(none.p.dir,'grant.json'));wrong.p.issue({},crypto.generateKeyPairSync('ed25519'));
 down.p.issue({activityExport:{endpoint:'https://127.0.0.1:9/in',required:true,maxDelaySeconds:5}});moved.p.issue({activityExport:{endpoint:logs.url+'/moved',required:true,maxDelaySeconds:5}});fs.chmodSync(path.join(open.p.dir,'grant.json'),0o666);
 // The version file is gone, but the activity log still remembers version 7.
 const wiped=folder('wiped',{policyVersion:6});fs.copyFileSync(path.join(day.data,'activity.jsonl'),path.join(wiped.data,'activity.jsonl'));
 back.p.issue({policyVersion:6});
 const [a,b,c,d,e,g,h,i,j]=await four([()=>browser('rollback',back.rig),()=>browser('missing',none.rig),()=>browser('other-key',wrong.rig),()=>browser('log-down',down.rig),()=>browser('log-moved',moved.rig),
  ()=>browser('stop-file',halt.rig,{ready:()=>fs.writeFileSync(path.join(halt.p.dir,'STOP'),'')}),()=>browser('log-dies',lost.rig,{ready:()=>dies.stop()}),()=>browser('loose',open.rig),()=>browser('wiped',wiped.rig)]);
 say(a.code===1&&/older than the one/.test(a.refused),'An older policy with a good signature is refused',a);
 say(j.code===1&&/older than the one/.test(j.refused),'Deleting the version file does not bring an older policy back',j);
 say(b.code===1&&/policy is missing/.test(b.refused),'A managed computer without its policy does not open as a personal browser',b);
 say(c.code===1&&/cannot be used/.test(c.refused),'A policy signed with another key is refused',c);
 if(process.platform!=='win32')say(i.code===1&&/changed by other users/.test(i.refused),'A policy file that anyone can edit is refused',i);
 say(d.code===1&&/log system cannot be reached/.test(d.refused),'With the required log system down, the browser does not open',d);
 say(e.code===1&&/log system cannot be reached/.test(e.refused),'A log address that redirects elsewhere does not count as delivered',e);
 say(g.code===2,'A stop file ends the session',g);
 say(h.code===2,'A required log system that dies during the day ends the session',h);
 logs.stop();
 const good=checks.filter(x=>x.ok).length,ok=good===checks.length;
 fs.writeFileSync(path.join(out,'results.json'),JSON.stringify({ok,checks,facts:f,seconds:Math.round((Date.now()-began)/100)/10},null,1)+'\n');
 console.log('\n'+(ok?'PASS':'FAIL')+'  '+good+' of '+checks.length+' checks, '+Math.round((Date.now()-began)/100)/10+' seconds');
 // The process ends by itself, so no output is cut off. A failed run keeps its folder.
 process.exitCode=ok?0:1;
 if(ok)fs.rmSync(work,{recursive:true,force:true,maxRetries:3});else console.log('Policy folders and logs are in '+work);
})().catch(e=>{console.error(e);process.exitCode=1;}).finally(()=>{
 // A missing receipt must not leave either fixture collector running.
 for(const server of collectors)if(server.listening){server.closeAllConnections();server.close();}
});
