'use strict';
// One command: npm run demo. Opens Quorum Browser on the two sample systems, under a
// signed sample policy, with a sample company log system printing what it receives.
//   npm run demo             both screens agree, the books do not
//   npm run demo -- all      the new system with all twelve faults
const {spawn,execFileSync}=require('node:child_process'),https=require('node:https'),crypto=require('node:crypto'),fs=require('node:fs'),os=require('node:os'),path=require('node:path');
const {build}=require('./sample-policy.cjs'),{start}=require('./server.cjs');
const root=path.join(__dirname,'..','..'),set=process.argv[2]||'clean',from=process.env.QB_CHECK_FOLDER,work=fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(),'qb-demo-')));
const key=path.join(work,'tls.key'),cert=path.join(work,'tls.crt'),data=path.join(work,'data');fs.mkdirSync(data,{mode:0o700});
execFileSync('openssl',['req','-x509','-newkey','rsa:2048','-nodes','-keyout',key,'-out',cert,'-days','2','-subj','/CN=127.0.0.1','-addext','subjectAltName=IP:127.0.0.1'],{stdio:'ignore'});
const tls={key:fs.readFileSync(key),cert:fs.readFileSync(cert)},fingerprint='sha256/'+crypto.createHash('sha256').update(new crypto.X509Certificate(tls.cert).raw).digest('base64');
(async()=>{
 const site=await start({tls}),log=https.createServer(tls,(q,r)=>{let b='';q.on('data',x=>{b+=x;});q.on('end',()=>{for(const l of b.trim().split('\n')){const e=JSON.parse(l);console.log('Company log  '+String(e.seq).padStart(3)+'  '+e.ts.slice(11,19)+'  '+e.action.padEnd(18)+' head '+e.head.slice(0,16));}r.writeHead(204);r.end();});});
 await new Promise(r=>log.listen(0,'127.0.0.1',r));
 const p=build(path.join(work,'QuorumProof','Browser'),{right:'F01+F02',from});
 p.issue({activityExport:{endpoint:'https://127.0.0.1:'+log.address().port+'/in',required:true}});
 fs.writeFileSync(path.join(work,'result-key.txt'),p.resultKey+'\n');fs.writeFileSync(path.join(work,'rig.json'),JSON.stringify({scenario:'demo',policy:p.dir,data,fingerprint,left:site.origin+'/run/clean/legacy/',right:site.origin+'/run/'+set+'/next/'}));
 console.log('Policy folder  '+p.dir+'\nResult key     '+path.join(work,'result-key.txt')+'\nClose the browser window to end the demo.\n');
 spawn(require('electron'),['.','--qb-demo'],{cwd:root,stdio:['ignore','ignore','ignore'],env:{...process.env,QB_RIG:path.join(work,'rig.json')}}).on('close',()=>{site.stop();log.closeAllConnections();log.close();console.log('\nWrites that reached the sample systems: '+site.writes.length);});
})().catch(e=>{console.error(e.message);process.exitCode=1;});
