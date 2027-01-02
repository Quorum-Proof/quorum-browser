'use strict';
const {app,BrowserWindow,WebContentsView,Menu,session,ipcMain,dialog,clipboard}=require('electron');
const {pathToFileURL}=require('node:url');
const path=require('node:path'), fs=require('node:fs'), os=require('node:os');
const {OVERRIDE,hash,decision,destination,engines,historyURL,management,methodsMatter,parseList,trackers}=require('./lib/policy.cjs');
const {record}=require('./lib/refusals.cjs');
const {clean,gaps,source}=require('./lib/extract.cjs');
const {Audit}=require('./lib/audit.cjs');
const {compare}=require('./lib/compare.cjs');
const {confirmCheck,confirmProof,namedCheck,proof}=require('./lib/control.cjs');
const {Refusal,accept,discover,keysFor,trusted}=require('./lib/managed.cjs'),{ActivityExport,poster}=require('./lib/siem.cjs'),{seal}=require('./lib/tieout.cjs');
const testMode=process.argv.includes('--qb-self-test');
// Tests and the demo run from source and bring their own policy folder. A packaged
// browser cannot.
const rig=!app.isPackaged&&(testMode&&process.argv.includes('--qb-managed-suite')||process.argv.includes('--qb-demo'))?require('../tests/erp/managed-driver.cjs'):null;
const root=app.getPath('appData'),place=rig?.place||discover({...(testMode?{folders:[]}:{}),personal:path.join(root,'QuorumProof','Browser'),flag:process.argv.includes('--managed')});
const managed=!!place,control=place?.dir||'';
// Developer preview on Windows keeps guest site data in memory. The local
// bookmark/workspace file remains separate and is never a credential store.
const partition=managed?'managed':process.platform==='win32'?'windows-temporary':'persist:personal';
const dataPath=rig?rig.data:testMode?fs.mkdtempSync(path.join(os.tmpdir(),'qb-run-')):path.join(root,'Quorum Browser',managed?'Managed':'Personal');
fs.mkdirSync(dataPath,{recursive:true,mode:0o700});
app.setPath('userData',dataPath);
app.setName('Quorum Browser');
app.enableSandbox();
if(testMode&&process.platform==='darwin')app.setActivationPolicy('accessory');
const shellURL=pathToFileURL(path.join(__dirname,'ui','index.html')).href;
const icon=path.join(__dirname,'assets','mark.png');
const sandbox={nodeIntegration:false,nodeIntegrationInSubFrames:false,nodeIntegrationInWorker:false,contextIsolation:true,sandbox:true,webSecurity:true,allowRunningInsecureContent:false,webviewTag:false,plugins:false,devTools:false,experimentalFeatures:false,disableDialogs:true,autoplayPolicy:'user-gesture-required'};
let win,profile,guard,audit,halted=false,closing=false,active=0,paired=0,next=1,privateSession;
let blocked=0,downloads=[],events=[],closed=[],proofResult=null,checking=false,tied=null;
let copy=null,ownKey=false,renewing=false,stock=false;
const tabs=new Map(), sessions=new Set(), certs=new WeakMap();
let rect={x:0,y:109,width:900,height:560}, refresh;
const current=()=>tabs.get(active);
const live=t=>!!(t&&tabs.get(t.id)===t&&t.view?.webContents&&!t.view.webContents.isDestroyed());
const wc=t=>t.view.webContents;
const ui=(name,data)=>{if(win&&!win.isDestroyed()&&!win.webContents.isDestroyed())win.webContents.send(name,data);};
const notice=message=>ui('qb:notice',String(message).slice(0,240));
const action=(cmd,arg)=>ui('qb:shortcut',{cmd,arg});
function stop(reason){
 if(halted)return;
 halted=true;
 for(const d of downloads)d.item?.cancel();
 for(const t of tabs.values())drop(t);
 for(const ses of sessions){ses.closeAllConnections().catch(()=>{});if(!ses.isPersistent())ses.clearData().catch(()=>{});}
 if(!testMode)dialog.showErrorBox('Quorum Browser stopped',reason);
 if(win&&!win.isDestroyed())win.destroy();
 app.exit(2);
}
// A newer signed policy arrived. Start again under it, with nothing left open.
function restart(){
 if(halted)return;
 try{const e=audit.add('policy.renewed','restarting');copy?.push(e);}catch{}
 halted=true;
 for(const d of downloads)d.item?.cancel();
 for(const t of tabs.values())drop(t);
 if(testMode)return rig.restarted();
 app.relaunch({args:process.argv.slice(1).filter(a=>!/^https?:/i.test(a))});app.exit(0);
}
function ready(){
 if(halted||renewing)return false;
 if(guard&&!guard.live()){
  const over=()=>stop('Managed access changed or expired. Contact your Runtime operator.');
  if(!guard.changed){over();return false;}
  // The new file may still be arriving. Nothing loads while it settles.
  renewing=true;setTimeout(()=>{if(guard.renewed())restart();else over();},testMode?80:1500);
  return false;
 }
 if(copy?.mustStop){stop('Activity could not be sent to your company log system, and your policy requires it. Browsing stopped.');return false;}
 return true;
}
function note(event,detail='',url=''){
 if(!ready())return false;
 let origin='';
 try{if(url)origin=new URL(url).origin;}catch{}
 if(audit){
  try{const e=audit.add(event,detail,origin);copy?.push(e);}catch{stop('Managed activity could not be recorded. Browsing stopped.');return false;}
 }else{events.unshift({action:event,detail,at:new Date().toISOString()});events.length=Math.min(events.length,50);}
 return true;
}
function save(){try{profile.save();}catch{notice('Changes could not be saved on this device.');}}
function snapshot(){
 const t=current();let cert=null;
 if(live(t)&&t.url.startsWith('https://')&&!t.error&&!t.loading&&wc(t).getURL()===t.url){
   try{cert=certs.get(wc(t).session)?.get(new URL(t.url).hostname)||null;}catch{}
 }
 return {active,paired,managed,volatileSites:!partition.startsWith('persist:'),blocked,version:app.getVersion(),chromium:process.versions.chrome,checking,proofResult,
  tabs:[...tabs.values()].map(t=>({id:t.id,url:t.url,title:t.title,refused:t.refused||[],secret:t.secret,pinned:t.pinned,muted:t.muted,baseline:t.baseline||null,loading:t.loading,error:t.error,home:!t.view&&!t.error,zoom:t.zoom,back:!!(live(t)&&wc(t).navigationHistory.canGoBack()),forward:!!(live(t)&&wc(t).navigationHistory.canGoForward())})),
  cert,history:profile.history,marks:profile.marks,sets:profile.sets,engine:profile.engine,remember:profile.remember,
  policy:{httpsOnly:profile.policy.httpsOnly,readOnly:profile.policy.readOnly,shields:profile.policy.shields,downloads:profile.policy.downloads,exportFiles:profile.policy.exportFiles,allow:profile.policy.allow,block:profile.policy.block,methodRules:profile.policy.methodRules||[],workspace:guard?.policy.workspace||'',expires:guard?.policy.expires||0,
   version:guard?.policy.policyVersion||0,signer:guard?.policy.signer||'',ownKey,machine:!!place?.machine},
  stock,copy:copy?.status()||null,checks:Object.entries(guard?.policy.checks||{}).map(([id,c])=>({id,title:c.title})),
  tied:tied&&{title:tied.title,ties:tied.receipt.ties,complete:tied.receipt.complete,values:tied.receipt.values,broken:tied.receipt.broken,outside:tied.receipt.outside,job:tied.receipt.job,passed:tied.receipt.runtime.passed,rows:tied.receipt.rows.filter(r=>r.ties===false).slice(0,60)},
  events:audit?[...audit.tail].reverse():events,head:audit?.head||'',records:audit?.seq||0,
  downloads:downloads.map(v=>({name:v.name,received:v.received,total:v.total,state:v.state,id:v.id})),trackerCount:trackers.length};
}
function update(){
 if(!win||win.isDestroyed()||closing||halted||refresh)return;
 refresh=setTimeout(()=>{refresh=null;if(!closing&&!halted)ui('qb:state',snapshot());},14);
}
function attach(){
 if(!win||win.isDestroyed()||closing||halted)return;
 const [width,height]=win.getContentSize();
 const x=0,y=Math.min(height,Math.max(92,rect.y)),w=Math.max(1,Math.min(width,rect.width)),h=Math.max(1,Math.min(height-y,rect.height));
 const a=current(),b=tabs.get(paired);
 const split=live(a)&&live(b)&&!a.error&&!b.error&&w>430;
 const ids=split?[a.id,b.id].sort((i,j)=>i-j):[active];
 for(const t of tabs.values())if(live(t)){
   const idx=ids.indexOf(t.id),show=idx>=0&&!t.error&&h>3;
   t.view.setVisible(show);
   if(show){
    const half=Math.floor((w-4)/2);
    t.view.setBounds({x:split&&idx===1?half+4:x,y,width:split?(idx===0?half:w-half-4):w,height:h});
   }
 }
}
function rejectNavigation(t,reason){
 if(t&&live(t)&&!t.error&&t.url&&wc(t).getURL()===t.url){
   t.pending='';t.lastBlock=reason;blocked++;
   if(!t.secret)note('blocked',reason);
   if(t.id===active)notice('Navigation stopped. '+reason);
   update();return;
 }
 deny(t,reason);
}
function deny(t,reason){
 blocked++;
 if(t&&!t.secret)note('blocked',reason);
 if(t){t.error=reason;t.loading=false;t.baseline=null;}
 attach();update();
}
// The text of a request body, empty when there is none. Null when the browser did not hand all of it over.
function bodyOf(parts){
 if(!parts?.length)return '';
 if(parts.some(p=>!p.bytes||p.file||p.blobUUID))return null;
 const all=Buffer.concat(parts.map(p=>p.bytes));
 return all.length<=1048576?all.toString('utf8'):null;
}
// A write that was stopped is shown on its tab and recorded once per page.
const WRITES=new Set(['Blocked by method rule','Read-only method policy','Request body holds a write','Request body could not be checked','Batch reaches another site','WebSockets unavailable in read-only mode','Unreadable request path','Method override header']);
const behind={list:[],since:0};
function refused(t,req,reason,secret){
 if(!WRITES.has(reason))return;
 if(!t){
  // A background worker has no tab to show it on. Record it, once for each address, and start over after ten minutes.
  // One that belongs to a private session leaves no record.
  if(secret)return;
  if(Date.now()-behind.since>600000){behind.list=[];behind.since=Date.now();}
  const why=record(behind.list,req,reason,200);if(why)note('blocked',why,req.url);
  return;
 }
 t.refused=t.refused||[];
 const why=record(t.refused,req,reason,20);
 if(why&&!t.secret&&!secret)note('blocked',why,req.url);
}
function setup(ses,privateSpace){
 if(sessions.has(ses))return;
 sessions.add(ses);certs.set(ses,new Map());
 ses.setPermissionCheckHandler(()=>false);
 ses.setPermissionRequestHandler((_contents,_permission,cb)=>cb(false));
 ses.setDevicePermissionHandler(()=>false);
 ses.setDisplayMediaRequestHandler((_req,cb)=>cb({}));
 ses.setSpellCheckerEnabled(false);
 // Defer trust decisions to Chromium. Never accept an otherwise invalid certificate.
 ses.setCertificateVerifyProc((request,cb)=>{
  try{
   const c=request.certificate;
   if(c&&request.errorCode===0){
    const records=certs.get(ses);
    records.set(request.hostname,{subject:c.subjectName,issuer:c.issuerName,until:c.validExpiry,from:c.validStart,fingerprint:c.fingerprint});
    if(records.size>500)records.delete(records.keys().next().value);
   }
  } finally {cb(-3);}
 });
 ses.webRequest.onBeforeRequest((req,cb)=>{
  const frame=req.resourceType==='mainFrame';
  if(!ready())return cb({cancel:true});
  if(!frame&&/^(?:data|blob|about):/.test(req.url))return cb({});
  const reason=decision(req.url,profile.policy,{method:req.method,body:profile.policy.methodRules?bodyOf(req.uploadData):null});
  if(!reason)return cb({});
  const t=[...tabs.values()].find(t=>live(t)&&wc(t).id===req.webContentsId);
  cb({cancel:true});
  if(frame)rejectNavigation(t,reason);else{blocked++;refused(t,req,reason,privateSpace);update();}
 });
 // A header can turn a permitted request into another method on the server.
 ses.webRequest.onBeforeSendHeaders((req,cb)=>{
  if(!methodsMatter(profile.policy)||!Object.keys(req.requestHeaders).some(k=>OVERRIDE.test(k)))return cb({});
  cb({cancel:true});blocked++;
  refused([...tabs.values()].find(t=>live(t)&&wc(t).id===req.webContentsId),req,'Method override header',privateSpace);update();
 });
 ses.on('will-download',(e,item,contents)=>{
   const t=[...tabs.values()].find(t=>live(t)&&wc(t)===contents);
   const name=path.basename(item.getFilename()).replace(/[\u0000-\u001f\u202a-\u202e\u2066-\u2069]/g,'').slice(0,160);
   if(!ready()||!t||!consumeInput(t)||t.id!==active||privateSpace||!profile.policy.downloads||decision(item.getURL(),profile.policy)){
     e.preventDefault();notice('Download denied. Use an active personal tab with downloads enabled.');return;
   }
   const file=dialog.showSaveDialogSync(win,{title:'Save download',defaultPath:path.join(app.getPath('downloads'),name||'file')});
   if(!file||!ready()||!profile.policy.downloads){e.preventDefault();return;}
   if(!note('download','approved',item.getURL())){e.preventDefault();return;}
   item.setSavePath(file);
   const d={item,name:path.basename(file),id:next++,total:item.getTotalBytes(),received:0,state:'downloading'};
   downloads.unshift(d);
   item.on('updated',(_e,state)=>{d.received=item.getReceivedBytes();d.state=state;update();});
   item.once('done',(_e,state)=>{d.received=item.getReceivedBytes();d.item=null;d.state=state;notice('Download '+state);update();});
   update();
 });
}
function drop(t){
 if(live(t)){
  const v=t.view;t.view=null;
  if(win&&!win.isDestroyed()) win.contentView.removeChildView(v);
  v.webContents.close({waitForBeforeUnload:false});
 }
}
function guestSession(secret){
 if(secret){
   if(!privateSession){privateSession=session.fromPartition('private-'+Date.now(),{cache:false});setup(privateSession,true);}
   return privateSession;
 }
 const s=session.fromPartition(partition,{cache:partition.startsWith('persist:')});setup(s,false);return s;
}
function changeTab(id,focus=true){
 if(!tabs.has(id))return;
 if(paired===id)paired=active;else if(id!==active)paired=0;
 active=id;attach();update();
 const t=current();if(focus&&live(t)&&!t.error)wc(t).focus();
}
function openTab(url='',secret=false){
 if(secret&&managed){notice('Private tabs are disabled in this workspace.');return;}
 if(tabs.size>=32){notice('Close a tab before opening another.');return;}
 const t={id:next++,view:null,url:'',title:'New tab',secret:!!secret,pinned:false,muted:false,zoom:100,error:'',loading:false};
 tabs.set(t.id,t);changeTab(t.id,false);if(url)navigate(t,url);else action('address');
 return t;
}
function closeTab(id){
 const t=tabs.get(id);if(!t)return;
 if(t.url&&!t.secret&&!managed&&!t.error&&profile.remember){const u=historyURL(t.url);if(u)closed=[u,...closed].slice(0,15);}
 const other=paired;
 drop(t);tabs.delete(id);
 if(other===id||active===id)paired=0;
 if(t.secret&&![...tabs.values()].some(x=>x.secret)){
   const last=privateSession;privateSession=null;
   if(last){sessions.delete(last);last.closeAllConnections().catch(()=>{});last.clearData().catch(()=>{});}
 }
 if(!tabs.size)openTab();else if(id===active)changeTab(tabs.has(other)?other:[...tabs.keys()].pop());
 attach();update();
}
function consumeInput(t){
 const recent=t.id===active&&t.inputAt&&Date.now()-t.inputAt>=0&&Date.now()-t.inputAt<=1800;
 t.inputAt=0;return recent;
}
function create(t){
 const view=new WebContentsView({webPreferences:{...sandbox,session:guestSession(t.secret)}});
 t.view=view;win.contentView.addChildView(view);view.setVisible(false);view.setBackgroundColor('#ffffff');
 const c=view.webContents;const valid=()=>live(t)&&wc(t)===c;
 c.setWebRTCIPHandlingPolicy('disable_non_proxied_udp');
 c.on('before-mouse-event',(_e,m)=>{if(valid()&&m.type==='mouseDown')t.inputAt=Date.now();});
 c.on('before-input-event',(_e,k)=>{if(valid()&&k.type==='keyDown'&&k.key==='Enter')t.inputAt=Date.now();});
 c.once('destroyed',()=>{
   if(t.view!==view||closing||halted)return;
   t.view=null;
   if(win&&!win.isDestroyed())win.contentView.removeChildView(view);
   closeTab(t.id);
 });
 c.on('will-prevent-unload',e=>{
   if(!valid()||closing||halted)return;
   const leave=dialog.showMessageBoxSync(win,{type:'question',buttons:['Stay','Leave page'],defaultId:0,cancelId:0,
      message:'Leave this page?',detail:'Changes on the current page may be lost.'});
   if(leave===1)e.preventDefault();else{t.pending='';t.loading=false;update();}
 });
 c.setAudioMuted(t.muted);c.setZoomFactor(t.zoom/100);
 c.setWindowOpenHandler(details=>{
  if(valid()&&ready()&&consumeInput(t)&&['foreground-tab','background-tab','new-window'].includes(details.disposition)&&!details.postBody&&/^https?:\/\//.test(details.url)&&!decision(details.url,profile.policy)){
   if(details.disposition!=='new-window')setImmediate(()=>{if(valid()&&ready())openTab(details.url,t.secret);});
   else notice('Popup blocked. Use the link menu to open it in a tab.');
  }
  return {action:'deny'};
 });
 const guardNavigation=(e,target)=>{
  const url=typeof target==='string'?target:e.url;
  if(!valid()||!ready()){e.preventDefault();return;}
  if(e.isMainFrame===false&&/^(about:blank|about:srcdoc|blob:|data:)/.test(url))return;
  const reason=decision(url,profile.policy);
  if(reason){e.preventDefault();if(e.isMainFrame!==false)rejectNavigation(t,reason);else{blocked++;refused(t,{method:'Navigation',url},reason);update();}}
 };
 c.on('will-navigate',guardNavigation);
 c.on('will-redirect',(e,url,_inPlace,main)=>{if(main!==false)guardNavigation(e,url);});
 c.on('will-frame-navigate',e=>guardNavigation(e,e.url));
 c.on('will-attach-webview',e=>e.preventDefault());
 c.on('before-input-event',shortcuts);
 c.on('focus',()=>{if(valid()&&paired===t.id)changeTab(t.id,false);});
 c.on('did-start-loading',()=>{if(valid()){t.loading=true;update();}});
 c.on('did-stop-loading',()=>{if(valid()){
   t.loading=false;t.pending='';
   if(!t.url&&!t.error){t.title='New tab';drop(t);attach();}
   update();
 }});
 c.on('did-start-navigation',(_e,url,_inPlace,main)=>{
   if(!valid()||(_e.isMainFrame??main)===false)return;
   const dest=_e.url??url;
   if(typeof dest==='string'&&/^https?:/.test(dest)){t.pending=dest;t.lastBlock='';update();}
 });
 function visited(url){
   if(!valid()||!ready()||!/^https?:/.test(url))return;
   const reason=decision(url,profile.policy);if(reason){deny(t,reason);return;}
   if(t.baseline&&t.baseline.page!==hash(url))t.baseline=null;
   t.url=url;t.pending='';t.error='';t.title=c.getTitle()||new URL(url).hostname;
   if(!t.secret){
    note('navigation','allowed',url);
    const clean=historyURL(url);
    if(profile.remember&&clean&&!managed){
      profile.history=[{url:clean,title:new URL(url).hostname},...profile.history.filter(x=>x.url!==clean)].slice(0,600);save();
    }
   }
   attach();update();
 }
 c.on('did-navigate',(_e,url)=>{if(valid())t.refused=[];visited(url);});
 c.on('did-navigate-in-page',(_e,url,main)=>{if(main)visited(url);});
 c.on('page-title-updated',(_e,title)=>{if(valid()&&!t.error){t.title=title.slice(0,150);update();}});
 c.on('found-in-page',(_e,out)=>{if(valid()&&active===t.id)ui('qb:matches',[out.activeMatchOrdinal,out.matches]);});
 c.on('render-process-gone',(_e,info)=>{if(valid()&&info.reason!=='clean-exit'){t.error='Page closed unexpectedly. Reload to try again.';drop(t);attach();update();}});
 c.on('did-fail-load',(_e,code,description,url,main)=>{
  if(!valid()||!main||t.error)return;
  if(code===-3){if(t.pending===url)t.pending='';update();return;}
  if(url&&/^https?:/.test(url))t.url=url;
  t.pending='';
  t.loading=false;t.error=code<=-200&&code>=-299?'Certificate check failed. This page cannot open.':code===-20&&t.lastBlock?t.lastBlock:'Page unavailable. '+description;
  attach();update();
 });
 c.on('context-menu',(_e,data)=>{
  if(!valid())return;
  const menu=[];
  if(/^https?:\/\//.test(data.linkURL)&&!decision(data.linkURL,profile.policy)){
    menu.push({label:'Open link in new tab',click:()=>openTab(data.linkURL,t.secret)});
    if(!managed)menu.push({label:'Copy link address',click:()=>clipboard.writeText(data.linkURL)});
  }
  if(data.isEditable)menu.push({role:'undo'},{role:'redo'},{type:'separator'},{role:'cut'},{role:'paste'});
  menu.push({role:'copy'},{role:'selectAll'},{type:'separator'},{label:'Back',enabled:c.navigationHistory.canGoBack(),click:()=>c.navigationHistory.goBack()},{label:'Reload',click:()=>c.reload()});
  Menu.buildFromTemplate(menu).popup({window:win});
 });
}
function navigate(t,raw) {
 if(!t||!ready())return;
 let url;try{url=destination(raw,profile.engine);}catch{notice('Enter a website or search. File and custom addresses are blocked.');return;}
 const reason=decision(url,profile.policy);
 if(reason){
   if(!live(t)||t.error){drop(t);t.url=url;t.title='Blocked';}
   rejectNavigation(t,reason);return;
 }
 if(t.error)drop(t);
 if(!live(t)){t.url='';t.title='Loading';create(t);}
 t.pending=url;t.lastBlock='';t.error='';t.loading=true;
 const c=wc(t);attach();update();c.loadURL(url).catch(()=>{});
}
// One reading of a page. Chromium keeps its own list of frames, so one that the
// page reader never reached counts as unread instead of going unnoticed.
async function readPage(contents){
 const known=()=>contents.mainFrame.framesInSubtree.length-1,before=known();
 // Electron holds this call until the page finishes loading, which may be never.
 let timer;const late=new Promise((_,no)=>{timer=setTimeout(()=>no(Error('The page did not answer. Reload it and try again.')),15000);});
 const sample=clean(await Promise.race([contents.executeJavaScriptInIsolatedWorld(910,[{code:source()}]),late]).finally(()=>clearTimeout(timer)));
 const missed=(contents.isDestroyed()?before:Math.min(before,known()))-sample.reachedFrames;
 // The page counts a frame from another site itself, so these come on top.
 if(missed>0)sample.unreadableFrames+=missed;
 return sample;
}
async function checkPage(t,saveBaseline){
 if(!live(t)||t.error||t.loading||t.secret||t.id!==active)throw Error('Choose a loaded regular page.');
 const before=t.url,contents=wc(t);
 if(!saveBaseline&&!t.baseline)throw Error('Record a reference first.');
 const sample=await readPage(contents),unread=gaps(sample);
 if(!ready()||!live(t)||contents!==wc(t)||t.id!==active||t.error||t.loading||t.url!==before||contents.getURL()!==before)throw Error('The page changed. Try again.');
 if(!sample.text.trim())throw Error(unread[0]?'Nothing here could be read. '+unread[0]:'No visible text to check.');
 const page=hash(before),digest=hash(JSON.stringify([sample.text,sample.frames,sample.unreadableFrames,sample.closedShadowHosts]));
 if(saveBaseline){
   t.baseline={page,digest,limited:sample.limited,at:Date.now(),outcome:'Recorded',unread};
 }else{
   if(t.baseline?.page!==page)throw Error('Record a new reference for this page.');
   t.baseline.outcome=t.baseline.digest===digest?'Sample matches':'Sample changed';
   t.baseline.checked=Date.now();t.baseline.limited=t.baseline.limited||sample.limited;t.baseline.unread=unread;
 }
 note('page.check',t.baseline.outcome,before);
 update();
}
async function comparison(opts={}){
 const a=current(),b=tabs.get(paired);
 if(!live(a)||!live(b)||a.error||b.error)throw Error('Open two pages in split view.');
 const [left,right]=[a,b].sort((x,y)=>x.id-y.id);
 if(left.loading||right.loading)throw Error('A page is still loading. Wait, or choose Stop, then compare.');
 const before=[left.url,right.url];
 const values=await Promise.all([readPage(wc(left)),readPage(wc(right))]);
 if(!ready()||!live(left)||!live(right)||left.error||right.error||![left.id,right.id].includes(active)||![left.id,right.id].includes(paired)||before[0]!==left.url||before[1]!==right.url||left.loading||right.loading)throw Error('Pages changed. Wait until both finish loading.');
 const result=compare(...values,opts);
 result.readings=values.map(v=>hash(v.text));result.unread=values.map(v=>gaps(v).length);
 result.names=[left.title,right.title];
 result.refused=[left,right].map(t=>t.refused||[]);
 if(!left.secret&&!right.secret)note('comparison',result.verdict+', '+result.typed.count+' differences, '+(result.typed.compared.cells+result.typed.compared.fields)+' values');
 return result;
}
// Ask a named check from the policy what the books hold for the values on two pages.
async function tieOut(id){
 const c=await comparison({values:true}),[left,right]=c.readings,p=guard.policy,title=p.checks?.[id]?.title;
 const job=namedCheck(control,guard,id,{values:c.typed.values,context:{workspace:p.workspace,policy:p.policyVersion,policy_sha256:p.digest,browser:app.getVersion(),screens:{left,right},unread:{left:c.unread[0],right:c.unread[1]}}});
 // Its fingerprint matched. If other users could change the file, it might not match when it starts.
 trusted(place,'check-'+id+(process.platform==='win32'?'.exe':''));
 if(!(await(testMode?rig.approve:confirmCheck)(win,title,job)))return;
 if(!note('check.request',id+', '+job.claims+' values'))return;
 checking=true;tied=null;update();
 try{
  const receipt=await job.run();
  if(note('check.result',receipt.job+', '+(receipt.ties?'ties':receipt.broken+' differ')))tied={title,receipt};
 }catch(e){note('check.unavailable',id+', result unverified');throw e;}
 finally{checking=false;update();}
}
async function saveTie(){
 if(!tied)return;
 if(!profile.policy.exportFiles)throw Error('Your policy does not allow saving files.');
 const text=seal(tied.receipt),{canceled,filePath}=await dialog.showSaveDialog(win,{title:'Save this receipt',defaultPath:'QuorumProof-receipt-'+tied.receipt.job+'.json',filters:[{name:'JSON',extensions:['json']}]});
 if(canceled||!filePath||!note('export','receipt '+tied.receipt.job))return;
 fs.writeFileSync(filePath,text,{mode:0o600});notice('Saved receipt · SHA-256 '+hash(text).slice(0,16));
}
async function captureVisible(contents){
 for(let attempt=0;attempt<4;attempt++){
   if(contents.isDestroyed())break;
   try{
     // A window the system is not drawing can leave this unanswered.
     const image=await Promise.race([contents.capturePage(undefined,{stayAwake:true}),new Promise((_,no)=>setTimeout(no,2500))]);
     if(!image.isEmpty())return image;
   }catch{}
   await new Promise(resolve=>setTimeout(resolve,150));
 }
 throw Error('This page has not painted yet. Wait for it to appear and try again.');
}
async function capture(kind){
 const t=current();
 if(!live(t)||t.error||!profile.policy.exportFiles||t.secret)throw Error('Exports require a regular tab and permission to save files.');
 const before=t.url;
 const suffix=kind==='pdf'?'pdf':'png';
 const {canceled,filePath}=await dialog.showSaveDialog(win,{title:'Save this page',defaultPath:'Quorum-'+Date.now()+'.'+suffix,filters:[{name:suffix.toUpperCase(),extensions:[suffix]}]});
 if(canceled||!filePath)return;
 if(!ready()||!live(t)||t.url!==before||active!==t.id||!filePath.toLowerCase().endsWith('.'+suffix))throw Error('Check the active page and file extension.');
 const data=kind==='pdf'?await wc(t).printToPDF({printBackground:true}):(await captureVisible(wc(t))).toPNG();
 if(!ready()||!live(t)||t.error||t.loading||wc(t).getURL()!==before||t.url!==before||!profile.policy.exportFiles||!data.length||active!==t.id)throw Error('Capture interrupted.');
 if(!note('export',suffix,before))return;
 fs.writeFileSync(filePath,data,{mode:0o600});notice('Saved '+suffix.toUpperCase()+' · SHA-256 '+hash(data).slice(0,16));
}
function menu(){
 const options=[
  {label:'New tab',accelerator:'CmdOrCtrl+T',click:()=>openTab()},
  {label:'Private tab',enabled:!managed,accelerator:'CmdOrCtrl+Shift+P',click:()=>openTab('',true)},
  {label:'Reopen closed tab',accelerator:'CmdOrCtrl+Shift+T',enabled:closed.length>0,click:()=>doAction('reopen')},
  {type:'separator'},
  {label:'Check page changes',click:()=>action('checks')},
  {label:'Search this page',accelerator:'CmdOrCtrl+F',click:()=>action('find')},
  {label:'Save viewport image',click:()=>doAction('png')},
  {label:'Save PDF',accelerator:'CmdOrCtrl+P',click:()=>doAction('pdf')},
  {label:'Zoom in',click:()=>doAction('zoom',10)}, {label:'Zoom out',click:()=>doAction('zoom',-10)}, {label:'Reset zoom',click:()=>doAction('zoom',0)},
  {label:'Mute or unmute tab',click:()=>doAction('mute')},
  {type:'separator'},
  ...[['marks','Bookmarks'],['sets','Workspaces'],['history','History'],['downloads','Downloads'],['policy','Privacy and policy'],['runtime','Runtime'],['about','About Quorum Browser']].map(([key,label])=>({label,click:()=>action(key)})),
  {type:'separator'},{label:'Quit',click:()=>app.quit()}
 ];
 Menu.buildFromTemplate(options).popup({window:win});
}
function shortcuts(e,input){
 if(input.type!=='keyDown')return;
 const key=input.key.toLowerCase();
 if(key==='f11'){e.preventDefault();win.setFullScreen(!win.isFullScreen());return;}
 if(key==='escape'){action('escape');return;}
 if(process.platform!=='darwin'&&input.alt&&['arrowleft','arrowright'].includes(key)){e.preventDefault();doAction(key==='arrowleft'?'back':'forward');return;}
 if(process.platform==='darwin'?!input.meta:!input.control)return;
 if(key==='tab'||/^[1-9]$/.test(key)){
  e.preventDefault();const ids=[...tabs.keys()];const idx=key==='tab'?(ids.indexOf(active)+(input.shift?-1:1)+ids.length)%ids.length:key==='9'?ids.length-1:Number(key)-1;
  if(ids[idx])changeTab(ids[idx]);return;
 }
 const cmd=(input.shift?{t:'reopen',p:'private',s:'png',d:'split'}:{l:'address',t:'new',n:'new',w:'close',r:'reload',d:'bookmark',f:'find',p:'pdf',h:'history',j:'downloads',k:'address',',':'policy','[':'back',']':'forward'})[key];
 if(['+','=','-','0'].includes(key)){e.preventDefault();doAction('zoom',key==='0'?0:key==='-'?-10:10);}
 else if(cmd){e.preventDefault();if(['address','find','history','downloads','policy'].includes(cmd))action(cmd);else doAction(cmd);}
}
async function clearLocalData(){
 if(managed)throw Error('Unavailable in a managed workspace.');
 guestSession(false);
 for(const d of downloads)d.item?.cancel();
 for(const t of tabs.values())drop(t);
 tabs.clear();paired=0;closed=[];profile.history=[];downloads=[];events=[];
 active=0;openTab();
 profile.save();
 for(const ses of sessions){
   await ses.closeAllConnections();await ses.clearData();await ses.clearCache();
   certs.get(ses)?.clear();
 }
 notice('Site data cleared.');
}
async function doAction(cmd,arg){
 try{
  if(!ready())return;
  const t=current();
  switch(cmd){
   case 'init':return snapshot();
   case 'area':{
    if(!arg||![arg.y,arg.width,arg.height].every(Number.isInteger))return;
    rect=arg;attach();return;
   }
   case 'visit':if(typeof arg==='string')navigate(t,arg);break;
   case 'new':openTab();break;
   case 'private':openTab('',true);break;
   case 'open':if(typeof arg==='string')openTab(arg,!!t?.secret);break;
   case 'close':closeTab(Number.isInteger(arg)?arg:active);break;
   case 'tab':changeTab(arg);break;
   case 'pin':if(t)t.pinned=!t.pinned;break;
   case 'reopen':if(closed.length)openTab(closed.shift());break;
   case 'home':if(t){drop(t);t.url='';t.error='';t.baseline=null;t.loading=false;t.title='New tab';paired=0;attach();}break;
   case 'split':{
     if(paired)paired=0;
     else{
       const b=[...tabs.values()].reverse().find(x=>live(x)&&!x.error&&x.id!==active&&x.secret===t?.secret);
       if(!b||!live(t)||t.error){notice('Open two pages of the same privacy type, then choose Split.');break;}
       paired=b.id;
     }
     attach();break;
   }
   case 'pageRecord':case 'pageCheck':await checkPage(t,cmd==='pageRecord');break;
   case 'pageForget':if(t)t.baseline=null;break;
   case 'compare':return await comparison();
   case 'back':if(live(t)&&wc(t).navigationHistory.canGoBack())wc(t).navigationHistory.goBack();break;
   case 'forward':if(live(t)&&wc(t).navigationHistory.canGoForward())wc(t).navigationHistory.goForward();break;
   case 'reload':if(t?.error)navigate(t,t.url);else if(live(t)){if(t.loading)wc(t).stop();else wc(t).reload();}break;
   case 'mute':if(live(t)){t.muted=!t.muted;wc(t).setAudioMuted(t.muted);}break;
   case 'zoom':if(live(t)&&[0,-10,10].includes(arg)){t.zoom=arg?Math.min(220,Math.max(50,t.zoom+arg)):100;wc(t).setZoomFactor(t.zoom/100);notice('Zoom '+t.zoom+'%');}break;
   case 'find':if(live(t)&&typeof arg?.text==='string'&&arg.text.length<=512){
     if(!arg.text)wc(t).stopFindInPage('clearSelection');
     else wc(t).findInPage(arg.text,{forward:!arg.previous,findNext:!arg.again});
   }break;
   case 'png':case 'pdf':await capture(cmd);break;
   case 'bookmark':{
    if(managed||t?.secret||t?.error||!live(t)){notice('Only regular personal pages can be saved.');break;}
    const u=historyURL(t.url);if(!u)break;
    if(profile.marks.some(x=>x.url===u)){profile.marks=profile.marks.filter(x=>x.url!==u);notice('Bookmark removed.');}
    else{profile.marks=[{title:t.title,url:u},...profile.marks].slice(0,300);notice('Saved without query or fragment.');}
    save();break;
   }
   case 'forget':if(!managed&&typeof arg==='string'){profile.marks=profile.marks.filter(x=>x.url!==arg);save();}break;
   case 'setSave':{
    if(managed||typeof arg!=='string'||!arg.trim())break;
    const entries=[...tabs.values()].filter(x=>!x.secret&&live(x)&&!x.error).map(x=>({title:x.title,url:historyURL(x.url)})).filter(x=>x.url);
    if(!entries.length)throw Error('Open at least one regular page first.');
    const name=arg.trim().slice(0,50);
    profile.sets=[{name,tabs:entries},...profile.sets.filter(x=>x.name!==name)].slice(0,32);
    save();notice('Saved '+entries.length+' regular tabs.');break;
   }
   case 'setLoad':case 'setDelete':{
    const group=profile.sets.find(x=>x.name===arg);if(!group||managed)break;
    if(cmd==='setDelete'){profile.sets=profile.sets.filter(x=>x!==group);save();}
    else{if(group.tabs.length+tabs.size>32)throw Error('Close some tabs first.');for(const x of group.tabs)openTab(x.url);}
    break;
   }
   case 'menu':menu();break;
   case 'clearHistory':profile.history=[];closed=[];save();notice('History cleared.');break;
   case 'clearData':{
    if(managed)break;
    const r=await dialog.showMessageBox(win,{buttons:['Cancel','Clear and close tabs'],defaultId:0,cancelId:0,message:'Clear local browsing data?',detail:'This closes your tabs and clears cookies, site data, cache and history. Your bookmarks and saved workspaces stay.'});
    if(r.response!==1)break;
    await clearLocalData();break;
   }
   case 'downloadCancel':downloads.find(d=>d.id===arg)?.item?.cancel();break;
   case 'policy':{
    if(managed||!arg||!Object.hasOwn(engines,arg.engine))throw Error('Managed rules cannot be edited here.');
    const pol={allow:parseList(arg.allow),block:parseList(arg.block)};
    for(const flag of ['readOnly','httpsOnly','shields','downloads','exportFiles']){
      if(typeof arg[flag]!=='boolean')throw Error('Select each setting.');pol[flag]=arg[flag];
    }
    profile.policy=pol;profile.engine=arg.engine;profile.remember=arg.remember===true;
    if(!profile.remember){profile.history=[];closed=[];}
    save();
    for(const item of downloads)if(!pol.downloads)item.item?.cancel();
    for(const tab of tabs.values())if(live(tab)){
      const reason=decision(tab.url,pol);
      if(reason){drop(tab);deny(tab,reason);}else wc(tab).reload();
    }
    note('policy','updated');notice('Saved. Open pages reloaded.');break;
   }
   case 'verify':return audit?audit.check():false;
   case 'runtime':{
    if(testMode||!managed||checking||!Number.isInteger(arg)||arg<1||arg>23)break;
    checking=true;proofResult=null;update();
    try{
      if(!(await confirmProof(win,arg)))return;
      if(!note('runtime.request','offline stock test'))return;
      trusted(place,process.platform==='win32'?'quorum-check.exe':'quorum-check');
      const receipt=await proof(control,guard,arg);
      if(note('runtime.verified',receipt.job))proofResult=receipt;
    }catch{note('runtime.unavailable','result unverified');notice('No verified result. Check Runtime before trying again.');}
    finally{checking=false;update();}
    break;
   }
   case 'tieOut':if(managed&&!checking&&typeof arg==='string'&&(!testMode||rig))await tieOut(arg);break;
   case 'tieSave':await saveTie();break;
   default:break;
  }
  update();
 }catch(e){notice(e instanceof TypeError?'The request could not be completed.':String(e.message).slice(0,150));return null;}
}
// Everything that has to hold before a managed browser opens its window.
async function startManaged(){
 const {keys,own}=keysFor(place,fs.readFileSync(path.join(__dirname,'assets','management.pub')));ownKey=own;
 try{guard=management(control,keys);}catch(e){throw new Refusal('The policy on this computer cannot be used. '+(e instanceof SyntaxError||e.code?'It is missing or damaged.':e.message)+' Contact your administrator.');}
 if(!guard.live())throw new Refusal('This managed workspace is stopped. Contact your administrator.');
 try{audit=new Audit(path.join(dataPath,'activity.jsonl'));}catch{throw new Refusal('The activity log on this computer cannot be used. Contact your administrator.');}
 const p=guard.policy;stock=!!p.connector&&fs.existsSync(path.join(control,process.platform==='win32'?'quorum-check.exe':'quorum-check'));
 try{accept(p,path.join(dataPath,'policy-version.json'),audit.policy);}catch(e){audit.add('policy.refused','version '+p.policyVersion);throw e;}
 audit.add('policy.accepted','version '+p.policyVersion+' digest '+p.digest);
 if(!p.activityExport)return;
 const ses=session.fromPartition('activity-export',{cache:false});rig?.trust(ses);
 copy=new ActivityExport({config:p.activityExport,log:audit.file,dir:dataPath,send:poster(ses,p.activityExport.endpoint)});
 if(copy.mustStop||p.activityExport.required&&!await copy.flush(Math.min(10000,p.activityExport.maxDelaySeconds*1000)))throw new Refusal('Your company log system cannot be reached, and your policy requires it. Check the connection and open the browser again.');
}
async function start(){
 if(managed)await startManaged();
 profile=require('./lib/profile.cjs')(dataPath,guard);
 const shellSession=session.fromPartition('trusted-shell',{cache:false});
 shellSession.setPermissionRequestHandler((_c,_p,cb)=>cb(false));
 shellSession.setPermissionCheckHandler(()=>false);
 shellSession.webRequest.onBeforeRequest((req,cb)=>cb({cancel:!req.url.startsWith('file:')}));
 win=new BrowserWindow({title:'Quorum Browser',width:1320,height:882,minWidth:840,minHeight:560,show:false,backgroundColor:'#101930',icon,
   webPreferences:{...sandbox,session:shellSession,preload:path.join(__dirname,'preload.cjs')}});
 win.webContents.setWindowOpenHandler(()=>({action:'deny'}));
 win.webContents.on('will-navigate',e=>e.preventDefault());
 win.webContents.on('before-input-event',shortcuts);
 win.on('resize',attach);
 win.on('close',()=>{closing=true;for(const t of tabs.values())drop(t);});
 win.on('closed',()=>app.quit());
 const menus=[{label:'Edit',submenu:['undo','redo','cut','copy','paste','selectAll'].map(role=>({role}))},{label:'Window',submenu:[{role:'minimize'},{role:'zoom'},{role:'togglefullscreen'}]}];
 if(process.platform==='darwin')menus.unshift({label:'Quorum Browser',submenu:[{role:'about'},{role:'hide'},{role:'quit'}]});
 Menu.setApplicationMenu(process.platform==='darwin'?Menu.buildFromTemplate(menus):null);
 ipcMain.handle('qb:command',(e,cmd,arg)=>{
  if(closing||halted||!win||win.isDestroyed()||e.sender.isDestroyed()||e.sender!==win.webContents)return;
  const frame=e.senderFrame;
  if(!frame||frame!==e.sender.mainFrame||frame.url!==shellURL||typeof cmd!=='string')return;
  return doAction(cmd,arg);
 });
 if(managed)setInterval(ready,1500).unref();
 openTab();note('browser.open',managed?'managed':'personal');
 win.loadURL(shellURL).then(async()=>{
  if(testMode){try{
   const qa=rig?.drive||require(!app.isPackaged&&process.argv.includes('--qb-erp-suite')?'../tests/erp/driver.cjs':'./test-driver.cjs');
   const value=await qa({win,tabs,snapshot,doAction,managed,ready,guard,profile,control,openTab,clearLocalData,shortcuts,certificateError,partition,captureVisible,readPage,tied:()=>tied});
   closing=true;
   process.stdout.write(JSON.stringify(value)+'\n',()=>app.exit(0));
  }catch(e){console.error('SELFTEST FAIL',String(e.stack).slice(0,1250));app.exit(1);}return;}
  win.show();win.focus();
  if(rig)return rig.open({win,doAction,snapshot,tabs});
  if(!managed&&process.platform==='win32')notice('Windows preview. Site data expires on exit. Saved pages and history stay on this device.');
  if(profile.recovered)notice('The old profile was archived. Check site controls before browsing.');
  const url=process.argv.find(x=>/^https?:\/\//i.test(x));if(url&&!profile.recovered)navigate(current(),url);
 }).catch(()=>app.exit(1));
}
function certificateError(e,c,_url,_err,_cert,cb,isMainFrame){
 e.preventDefault();cb(false);
 const t=[...tabs.values()].find(x=>live(x)&&wc(x)===c);
 if(isMainFrame&&t)rejectNavigation(t,'Certificate check failed');
}
app.on('certificate-error',certificateError);
app.on('select-client-certificate',(e,_c,_url,_list,cb)=>{e.preventDefault();cb();});
app.on('login',(e,_c,_d,_auth,cb)=>{e.preventDefault();cb();});
app.on('web-contents-created',(_e,c)=>c.on('will-attach-webview',e=>e.preventDefault()));
app.on('open-url',(e,url)=>{e.preventDefault();if(win&&!testMode&&/^https?:\/\//i.test(url))openTab(url);});
if(!app.requestSingleInstanceLock()){app.quit();}
else{
 app.on('second-instance',(_e,args)=>{if(win&&!win.isDestroyed()){win.restore();win.show();win.focus();const url=args.find(x=>/^https?:\/\//i.test(x));if(url)openTab(url);}});
 app.whenReady().then(start).catch(e=>{if(testMode)console.error('START REFUSED',e?.message);else dialog.showErrorBox('Cannot start Quorum Browser',e instanceof Refusal?e.message:managed?'Check the signed policy, local activity log and Runtime availability.':'Check the application files and local profile.');app.exit(1);});
}
