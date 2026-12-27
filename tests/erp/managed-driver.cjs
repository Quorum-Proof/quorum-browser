'use strict';
// Loaded by the browser only when it runs from source with --qb-managed-suite or
// --qb-demo. It brings a made-up policy folder. The suite then plays one scenario
// inside the real application, and the demo opens the two systems and steps aside.
const {app,session}=require('electron');
const fs=require('node:fs'),path=require('node:path');
const {start}=require('./server.cjs'),{seal}=require('../../app/lib/tieout.cjs');
const rig=JSON.parse(fs.readFileSync(process.env.QB_RIG,'utf8')),out={ok:false,scenario:rig.scenario,facts:{}};
const sleep=ms=>new Promise(r=>setTimeout(r,ms)),ours=(r,cb)=>cb(r.certificate.fingerprint===rig.fingerprint?0:-3);
const until=async(fn,what,ms=9000)=>{const end=Date.now()+ms;do{if(await Promise.race([fn(),sleep(Math.max(1,end-Date.now()))]))return;await sleep(40);}while(Date.now()<end);throw Error('Timed out waiting for '+what);};
const say=()=>new Promise(done=>process.stdout.write(JSON.stringify(out)+'\n',done));
let server;
module.exports={
 place:{dir:rig.policy,machine:true,owner:process.getuid?.()??0},data:rig.data,
 trust:ses=>ses.setCertificateVerifyProc(ours),
 approve:async(_win,title,job)=>{out.facts.asked={title,claims:job.claims,left:job.left};return true;},
 // The demo. A person takes it from here.
 async open({win,doAction,snapshot,tabs}){
  win.setSize(1500,960);win.center();
  const now=()=>tabs.get(snapshot().active);
  await doAction('visit','https://127.0.0.1:9/');await until(()=>!now().loading,'the closed port');session.fromPartition('managed').setCertificateVerifyProc(ours);
  await doAction('visit',rig.left);await until(()=>!now().loading,'the old system');await doAction('open',rig.right);await until(()=>!now().loading,'the new system');await doAction('split');
 },
 async restarted(){out.facts.restarted=true;out.ok=true;await say();app.exit(0);},
 async drive({win,tabs,snapshot,doAction,captureVisible,tied}){
  if(process.platform!=='linux'){win.setOpacity(process.platform==='win32'?0.01:0);win.setFocusable(false);}
  win.setSize(1680,1040);win.showInactive();
  const now=()=>tabs.get(snapshot().active),page=()=>now()?.view?.webContents,ui=s=>win.webContents.executeJavaScript(s);
  await until(()=>ui("!!document.querySelector('.tab.selected')"),'the toolbar');
  if(rig.scenario!=='work'){
   // The rest happens from outside: a stop file, or a log system that goes away.
   process.stdout.write('READY\n');
   for(let i=0;i<200;i++){await doAction('visit','https://blocked'+i+'.invalid/');await sleep(40);}
   throw Error('The browser kept running');
  }
  const tls={key:fs.readFileSync(rig.key),cert:fs.readFileSync(rig.cert)};server=await start({tls});
  const s=snapshot();Object.assign(out.facts,{managed:s.managed,version:s.policy.version,ownKey:s.policy.ownKey,machine:s.policy.machine,signer:s.policy.signer,flag:process.argv.includes('--managed')});
  await doAction('private');out.facts.privateTabs=[...tabs.values()].filter(t=>t.secret).length;
  await doAction('policy',{engine:'Google',remember:true,allow:'',block:'',httpsOnly:false,readOnly:false,shields:false,downloads:true,exportFiles:true});out.facts.stillReadOnly=snapshot().policy.readOnly;
  const visit=async(url,wait)=>{await doAction('visit',url);await until(()=>now().error||page()?.getURL()===url&&!now().loading,'navigation to '+url);if(now().error)throw Error(now().error+' '+url);if(wait)await until(()=>page().executeJavaScript("document.documentElement.dataset.ready==='yes'"),'the new system');};
  // A closed port creates the managed session without a certificate. Chromium remembers
  // its first answer for each one, so the sample certificate is trusted before it is seen.
  await doAction('visit','https://127.0.0.1:9/');await until(()=>!now().loading,'the closed port');session.fromPartition('managed').setCertificateVerifyProc(ours);
  await visit(server.origin+'/run/clean/legacy/');
  await doAction('open',server.origin+'/run/clean/next/');await until(()=>page()?.getURL().endsWith('/next/')&&!now().loading,'the second tab');await visit(server.origin+'/run/clean/next/',true);
  await doAction('split');
  const c=await doAction('compare');out.facts.screens={verdict:c.verdict,differences:c.typed.count,values:c.typed.compared.cells+c.typed.compared.fields};
  // Both screens agree. The books behind the new one are 47 cents short.
  await doAction('tieOut','erp-cutover');const r=tied()?.receipt;
  if(!r)throw Error('No receipt');
  out.facts.books={ties:r.ties,complete:r.complete,values:r.values,outside:r.outside,runtime:r.runtime,job:r.job,broken:r.rows.filter(x=>x.ties===false).map(x=>[x.key,x.field,x.left,x.books.left,x.right,x.books.right,x.why.join('. ')])};
  fs.writeFileSync(path.join(rig.out,'receipt.json'),seal(r));
  if(rig.sampleRerun){
   // This branch runs only in the synthetic source test. Keep the policy,
   // program, screens and test key fixed while loading clean sample books.
   const file=path.join(rig.policy,'books.json'),bytes=fs.readFileSync(file);
   const clean=require('./sample-policy.cjs').ledger('clean');
   const before=JSON.parse(bytes);
   if(JSON.stringify(before.left)!==JSON.stringify(clean) ||
      JSON.stringify(before.right)!==JSON.stringify(require('./sample-policy.cjs').ledger('F01+F02')))
    throw Error('Expected the two example ledgers');
   try{
    fs.writeFileSync(file,JSON.stringify({left:clean,right:clean},null,1));
    await doAction('tieOut','erp-cutover');
    const repaired=tied()?.receipt;
    if(!repaired||repaired===r||!repaired.complete||!repaired.ties)throw Error('Second comparison did not clear');
    fs.writeFileSync(path.join(rig.out,'receipt-clean.json'),seal(repaired));
   }finally{
    fs.writeFileSync(file,bytes);
   }
   // Confirm that the very same check still reports the restored error.
   await doAction('tieOut','erp-cutover');
   const control=tied()?.receipt;
   if(!control||control===r||control.ties||!control.complete)throw Error('Control did not fail');
   fs.writeFileSync(path.join(rig.out,'receipt-control.json'),seal(control));
  }
  await ui("document.querySelector('.mode').click()");await until(()=>ui("document.getElementById('contents').textContent.includes('do not tie')"),'the result on screen');
  if(rig.picture)try{
   await ui("[...document.querySelectorAll('#contents h3')].find(h=>h.textContent.startsWith('Tie these')).scrollIntoView();document.getElementById('notice').hidden=true");await sleep(350);
   const {nativeImage}=require('electron'),px=async wc=>nativeImage.createFromBuffer((await captureVisible(wc)).toPNG()),shell=await px(win.webContents),z=shell.getSize(),k=z.width/win.getContentSize()[0],canvas=Buffer.from(shell.toBitmap());
   for(const t of tabs.values())if(t.view?.getVisible()){const im=await px(t.view.webContents),q=im.getSize(),b=t.view.getBounds(),d=im.toBitmap(),x=Math.round(b.x*k),y=Math.round(b.y*k),w=Math.min(q.width,z.width-x)*4;for(let i=0;i<q.height&&i+y<z.height;i++)d.copy(canvas,((i+y)*z.width+x)*4,i*q.width*4,i*q.width*4+w);}
   fs.writeFileSync(path.join(rig.out,'4-screens-agree-books-do-not.png'),nativeImage.createFromBitmap(canvas,{width:z.width,height:z.height}).toPNG());
  }catch(e){out.facts.noPicture=e.message;}
  // The write rules hold under the signed policy too.
  for(const f of ['F10','F11']){await visit(server.origin+'/run/'+f+'/next/',true);}
  out.facts.stopped=now().refused.map(x=>x.reason);out.facts.wrote=server.writes.length;
  // A program that other users can change gets nothing, and neither does a swapped one.
  const bin=path.join(rig.policy,'check-erp-cutover');
  if(process.platform!=='win32'){fs.chmodSync(bin,0o777);await visit(server.origin+'/run/clean/next/',true);const loose=tied();await doAction('tieOut','erp-cutover');out.facts.looseProgramRan=tied()!==loose;fs.chmodSync(bin,0o755);}
  fs.appendFileSync(bin,'\n');await visit(server.origin+'/run/clean/next/',true);const before=tied();await doAction('tieOut','erp-cutover');out.facts.swappedProgramRan=tied()!==before;
  out.facts.log=await doAction('verify');await until(()=>snapshot().copy.waiting===0,'the log system to catch up');out.facts.copy=snapshot().copy;out.facts.records=snapshot().records;
  // Last, the administrator issues version 8. The browser restarts under it.
  fs.copyFileSync(rig.next,path.join(rig.policy,'grant.json'));
  await until(()=>out.facts.restarted,'the restart',6000);
  return out;
 }
};
