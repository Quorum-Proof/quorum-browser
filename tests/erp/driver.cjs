'use strict';
// Runs inside Quorum Browser with a temporary profile and sample pages on this
// machine. It opens the old system beside the new one and asks one question: does
// the browser catch every planted fault, and stay quiet when there is none?
const {nativeImage}=require('electron');
const fs=require('node:fs'),path=require('node:path');
const {faults,start}=require('./server.cjs'),cases=require('./reader-cases.cjs');
const {erpReads,methodRules}=require('../../app/lib/policy.cjs');
const sleep=ms=>new Promise(r=>setTimeout(r,ms));
const bare=s=>String(s||'').replace(/-/g,'');

module.exports=async({win,tabs,snapshot,doAction,profile,captureVisible,readPage})=>{
 if(process.platform!=='linux'){win.setOpacity(process.platform==='win32'?0.01:0);win.setFocusable(false);}
 win.setSize(1680,1040);win.showInactive();
 const server=await start({cases}),out=process.env.QB_ERP_OUT||'';
 const part=(process.argv.find(a=>a.startsWith('--qb-part='))||'').slice(10),began=Date.now();
 let at='';const step=s=>{at=s;if(process.env.QB_ERP_TRACE)process.stderr.write('TRACE '+part+' '+(Date.now()-began)+' ms '+s+'\n');};
 const limit=setTimeout(()=>{process.stderr.write('SELFTEST FAIL stuck at '+at+'\n');process.exit(1);},45000);
 const now=()=>tabs.get(snapshot().active),page=()=>now()?.view?.webContents,ui=s=>win.webContents.executeJavaScript(s);
 const until=async(fn,what,ms=9000)=>{const end=Date.now()+ms;do{if(await Promise.race([fn(),sleep(Math.max(1,end-Date.now()))]))return;await sleep(40);}while(Date.now()<end);throw Error('Timed out waiting for '+what);};
 const visit=async(url,ready)=>{
  await doAction('visit',url);
  await until(()=>now().error||page()?.getURL()===url&&(!now().loading||ready==='early'),'navigation to '+url);
  if(now().error)throw Error(now().error+' '+url);
  if(ready==='early')await sleep(500);
  if(ready==='screen')await until(()=>page().executeJavaScript("document.documentElement.dataset.ready==='yes'"),'the new system');
 };
 const settings={engine:'DuckDuckGo',remember:false,allow:'127.0.0.1',block:'',httpsOnly:false,readOnly:true,shields:true,downloads:false,exportFiles:true};
 const rules=methodRules([...erpReads,{method:'GET',path:'*/ap/post-invoice*',effect:'block',note:'Posts an invoice'}]);
 const result={ok:false,reader:[],clean:[],faults:[],together:null,controls:[],shots:[]};
 // Pictures are for people. A missing one is noted and never changes the result.
 const shoot=name=>out?picture(name).catch(e=>{result.noPicture=[...(result.noPicture||[]),name+'. '+e.message];}):null;
 async function picture(name){
  await ui("document.getElementById('notice').hidden=true;document.getElementById('contents').scrollTop=0");
  await sleep(350);
  const px=async wc=>nativeImage.createFromBuffer((await captureVisible(wc)).toPNG()),base=await px(win.webContents);
  const size=base.getSize(),scale=size.width/win.getContentSize()[0],canvas=Buffer.from(base.toBitmap());
  // The two pages are separate views above the toolbar. Put each back where it sits.
  for(const t of tabs.values())if(t.view?.getVisible()){
   const im=await px(t.view.webContents),s=im.getSize(),b=t.view.getBounds(),pixels=im.toBitmap(),x=Math.round(b.x*scale),y=Math.round(b.y*scale),w=Math.min(s.width,size.width-x)*4;
   for(let r=0;r<s.height&&r+y<size.height;r++)pixels.copy(canvas,((r+y)*size.width+x)*4,r*s.width*4,r*s.width*4+w);
  }
  fs.mkdirSync(out,{recursive:true});
  const file=path.join(out,name+'.png');fs.writeFileSync(file,nativeImage.createFromBitmap(canvas,{width:size.width,height:size.height}).toPNG());result.shots.push(name+'.png');
 }
 try{
  await until(()=>ui("!!document.querySelector('.tab.selected')"),'the toolbar');
  await doAction('policy',settings);
  // 1. The page reader.
  if(part!=='screens')for(const [i,c] of cases.entries()){
   if(c.skip){result.skipped=[...(result.skipped||[]),c.name+'. '+c.skip];continue;}
   step(c.name);
   await visit(server.origin+'/case/'+i,c.early?'early':'');
   if(c.early){page().stop();await until(()=>!now().loading,'the stop button');}
   const got=await readPage(page()),lines=got.text.split('\n').filter(Boolean),bad=[];
   if(c.want&&JSON.stringify(lines)!==JSON.stringify(c.want))bad.push('read '+JSON.stringify(lines));
   for(const [k,v] of Object.entries(c.counts||{}))if(got[k]!==v)bad.push(k+' '+got[k]+', wanted '+v);
   if('limited' in c&&got.limited!==c.limited)bad.push('limited '+got.limited);
   if(c.head&&JSON.stringify(got.head)!==JSON.stringify(c.head))bad.push('header lines '+JSON.stringify(got.head));
   for(const s of c.absent||[])if(got.text.includes(s))bad.push('leaked '+s);
   if(c.where&&got.where[0]?.label!==c.where)bad.push('unnamed gap');
   result.reader.push({name:c.name,ok:!bad.length,...(bad.length?{bad}:{})});
  }
  if(part==='reader'){
   // Then every way to write, first with the rules and then without them.
   step('every way to write');
   const tries=async()=>{const n=server.writes.length;await visit(server.origin+'/case/0?'+n,'early');await sleep(1200);return [...new Set(server.writes.slice(n).map(w=>(/(?:by=|post )(\w+)/.exec(w.what)||[0,w.by])[1]))].sort();};
   profile.policy.methodRules=rules;const held=await tries(),told=(now().refused||[]).reduce((n,r)=>n+r.count,0);
   profile.policy.methodRules=undefined;profile.policy.readOnly=false;const loose=await tries();
   result.reader.push({name:'read-only rules hold against '+loose.length+' ways to write ('+loose.join(', ')+')',ok:!held.length&&loose.length>=14&&told>=loose.length,...(held.length||told<loose.length?{bad:['reached the server: '+(held.join(', ')||'none'),'shown to the person: '+told]}:{}),told});
   result.ok=result.reader.every(r=>r.ok);return result;
  }
  // 2. The two systems side by side.
  step('side by side');
  profile.policy.methodRules=rules;
  await visit(server.origin+'/run/clean/legacy/');
  await doAction('open',server.origin+'/run/clean/next/');
  await until(()=>page()?.getURL().endsWith('/next/')&&!now().loading,'the second tab');
  const right=now().id;await doAction('split');
  const check=async set=>{
   if(snapshot().active!==right)await doAction('tab',right);
   const before=server.writes.length;step('check '+set);
   await visit(server.origin+'/run/'+set+'/next/','screen');
   const c=await doAction('compare');
   if(!c)throw Error('No comparison for '+set);
   return {...c,wrote:server.writes.slice(before)};
  };
  const line=r=>({verdict:r.verdict,differences:r.typed.count,compared:r.typed.compared,warnings:r.warnings,notChecked:r.typed.unpaired,stopped:r.refused[1].map(x=>x.method+' '+x.path+', '+x.reason),wroteToServer:r.wrote.length});
  const found=(f,r)=>{
   const e=f.expect;
   if(e.refused)return r.refused[1].some(x=>x.reason===e.refused&&x.method===e.method&&x.path.endsWith(e.path))&&!r.wrote.length;
   if(e.warning)return r.warnings.some(w=>w.startsWith(e.warning))&&r.verdict!=='match';
   return r.typed.discrepancies.some(d=>d.kind===e.kind&&(!e.key||bare(d.key)===bare(e.key))&&(!e.field||d.field===e.field)&&(!e.what||d.what===e.what));
  };
  const expected=(list,d)=>list.some(f=>f.expect.kind===d.kind&&bare(f.expect.key)===bare(d.key)&&(!f.expect.field||f.expect.field===d.field)||(f.follows||[]).some(x=>x===d.field||x===d.key+' '+d.field));
  const extra=(list,r)=>r.typed.discrepancies.filter(d=>!expected(list,d)).map(d=>[d.kind,d.key,d.field].filter(Boolean).join(' '));
  for(let n=1;n<=3;n++){
   const r=await check('clean');
   result.clean.push({run:n,ok:r.verdict==='match'&&!r.typed.count&&!r.warnings.length&&!r.refused.flat().length&&!r.wrote.length,falseAlarms:r.typed.count+r.refused.flat().length+r.warnings.length+r.typed.unpaired.length,...line(r)});
   if(n===1){await ui("document.querySelector('[data-cmd=compare]').click()");await until(()=>ui("document.getElementById('contents').textContent.includes('Values match')"),'the clean result');await shoot('1-clean-switch');await ui("document.querySelector('[data-cmd=hide]').click()");}
  }
  for(const f of faults){
   const r=await check(f.id),surprise=extra([f],r);
   const shown=r.typed.discrepancies.find(d=>expected([f],d)&&!(f.follows||[]).includes(d.field));
   result.faults.push({id:f.id,title:f.title,caught:found(f,r),surprise,evidence:shown?{row:shown.key,column:shown.field,left:shown.left,right:shown.right,what:shown.what}:f.expect.refused?r.refused[1].find(x=>x.reason===f.expect.refused):r.warnings[0],...line(r)});
   if(f.id==='F01'){await ui("document.querySelector('[data-cmd=compare]').click()");await until(()=>ui("document.getElementById('contents').textContent.includes('Off by -0.47')"),'the 47 cents');await shoot('2-forty-seven-cents');await ui("document.querySelector('[data-cmd=hide]').click()");}
  }
  const all=await check('all');
  result.together={caught:faults.filter(f=>found(f,all)).map(f=>f.id),missed:faults.filter(f=>!found(f,all)).map(f=>f.id),surprise:extra(faults,all),...line(all)};
  await ui("document.querySelector('[data-cmd=compare]').click()");await until(()=>ui("document.getElementById('contents').textContent.includes('Stopped. Blocked by method rule.')"),'the full result');await shoot('3-all-twelve');await ui("document.querySelector('[data-cmd=hide]').click()");
  // 3. Controls. With a protection taken away, the same fault must get through. If
  // it does not, the suite proves nothing.
  profile.policy.methodRules=methodRules(erpReads);
  const c10=await check('F10');result.controls.push({name:'Without the path rule, the refresh link posts an invoice',ok:c10.wrote.length===1,wrote:c10.wrote});
  profile.policy.methodRules=methodRules([{method:'POST',path:'*/$batch',effect:'allow'}]);
  const c11=await check('F11');result.controls.push({name:'Without the body check, the hidden write goes through',ok:c11.wrote.some(w=>w.by==='POST batch'),wrote:c11.wrote});
  profile.policy.methodRules=undefined;
  const c0=await check('clean');result.controls.push({name:'Without an allow rule, batched reads are blocked and the check says so',ok:c0.verdict!=='match'&&c0.refused[1].some(x=>x.reason==='Read-only method policy'),verdict:c0.verdict});
  await visit(server.origin+'/case/'+cases.findIndex(c=>c.early),'early');
  const asked=Date.now(),none=await doAction('compare');
  await until(()=>ui("document.getElementById('notice').textContent.includes('still loading')"),'the still loading notice',2000);
  result.controls.push({name:'A page that never finishes loading gets an answer, not silence',ok:none===null&&Date.now()-asked<2000});
  page().stop();await until(()=>!now().loading,'the stop button');
  profile.policy.methodRules=rules;await visit(server.origin+'/run/clean/next/','screen');
  const plain=await Promise.all([...tabs.values()].filter(t=>t.view).map(t=>t.view.webContents.executeJavaScript('document.body.innerText')));
  result.controls.push({name:'Plain page text, as read before, holds no invoice from either system',ok:plain.length===2&&plain.every(s=>!/INV-?10422/.test(s))});
  result.ok=result.clean.length===3&&result.clean.every(r=>r.ok&&!r.falseAlarms)&&result.faults.length===12&&result.faults.every(f=>f.caught&&!f.surprise.length)&&!result.together.missed.length&&!result.together.surprise.length&&result.controls.every(c=>c.ok)&&(result.reader||[]).every(r=>r.ok);
 }finally{clearTimeout(limit);server.stop();}
 return result;
};
