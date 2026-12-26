'use strict';
// Opt-in QA in a new temporary profile. The fixtures and comparison stay local.
// No access to a user's browsing profile and no ability to run managed jobs.
const {app,session}=require('electron');
const assert=require('node:assert/strict');
const http=require('node:http'),fs=require('node:fs'),path=require('node:path');
const sleep=ms=>new Promise(r=>setTimeout(r,ms));
const until=async(fn,what,ms=6000)=>{
 const end=Date.now()+ms;
 do{if(await fn())return;await sleep(55);}while(Date.now()<end);
 throw Error('Timed out waiting for '+what);
};
module.exports=async({win,tabs,snapshot,doAction,managed,ready,guard,openTab,clearLocalData,shortcuts,certificateError,partition,captureVisible})=>{
 if(process.platform!=='linux'){win.setOpacity(process.platform==='win32'?0.01:0);win.setFocusable(false);win.showInactive();}
 else if(process.env.QB_VIRTUAL_DISPLAY==='1')win.showInactive();
 const errors=[];win.webContents.on('console-message',e=>{if(e.level==='error')errors.push(e.message.slice(0,150));});
 const tests=[],pass=(label,v=true)=>{assert.ok(v,label);tests.push(label);};
 const ui=s=>win.webContents.executeJavaScript(s);
 const now=()=>tabs.get(snapshot().active),page=()=>now()?.view?.webContents;
 const go=async url=>{await doAction('visit',url);await until(()=>now().error||(!now().loading&&page()?.getURL()===url),'navigation');};
 await until(()=>ui("!!document.querySelector('.tab.selected')"),'shell init');
 await ui('document.fonts.ready.then(()=>document.images[1].decode()).then(()=>true)');await sleep(250);
 pass('local shell',await ui("document.getElementById('stage').clientWidth>500 && typeof require==='undefined' && typeof desk==='object'"));
 const file=path.join(app.getPath('userData'),'start.png');
 const image=await captureVisible(win.webContents);
 if(!image.isEmpty())fs.writeFileSync(file,image.toPNG());
 await ui("document.querySelector('[data-cmd=policy]').click()");
 await until(()=>ui("!!document.querySelector('#contents textarea')"),'site controls');
 pass('site controls',await ui("document.querySelector('#contents textarea').disabled")==managed);
 await ui("document.querySelector('[data-cmd=hide]').click()");
 if(managed){
  pass('signed workspace',ready()&&guard.live()&&snapshot().managed);
  await doAction('private');openTab('',true);pass('private tabs unavailable from menu or shortcuts',!now().secret&&tabs.size===1);
  await doAction('visit','https://example.invalid/');pass('workspace restriction',!!now().error);
  pass('local log',await doAction('verify'));
  pass('test cannot submit jobs',await doAction('runtime',11)===undefined&&!snapshot().checking&&!snapshot().proofResult);
 }else{
  const persistent=session.fromPartition(partition);
  if(process.platform==='win32')pass('Windows temporary site data',!persistent.isPersistent()&&snapshot().volatileSites);
  const cookie={url:'https://fixture.invalid/',name:'fixture',value:'synthetic'};
  await persistent.cookies.set(cookie);
  assert.equal((await persistent.cookies.get({url:cookie.url})).length,1);
  await clearLocalData();
  pass('clear data at startup',(await persistent.cookies.get({url:cookie.url})).length===0);
  const received=[];
  const server=http.createServer((req,res)=>{
    received.push([req.method,req.url]);
    if(req.url==='/slow')return;
    if(req.url==='/redirect'){res.writeHead(302,{Location:'https://outside.invalid/'});res.end();return;}
    res.setHeader('Content-Type','text/html');
    res.end('<!doctype html><meta charset="utf-8"><title>Fixture</title><h1>Small store</h1><p>'+ (req.url==='/right'?12:13)+' left</p><a href="/redirect">Next</a>');
  });
  try{
   await new Promise(resolve=>server.listen(0,'127.0.0.1',resolve));
   const origin='http://127.0.0.1:'+server.address().port;
   const settings={engine:'DuckDuckGo',remember:true,allow:'127.0.0.1',block:'',httpsOnly:false,readOnly:true,shields:true,downloads:false,exportFiles:true};
   await doAction('visit',origin+'/');pass('HTTPS by default',now().error==='HTTPS required');
   await doAction('policy',settings);
   const url=origin+'/left?sample=demo#here';
   await ui("(()=>{const e=document.querySelector('#url');e.value="+JSON.stringify(url)+";e.dispatchEvent(new KeyboardEvent('keydown',{key:'Enter'}));return true})()");
   await until(()=>!now().loading&&page()?.getURL()===url,'address bar');
   pass('address bar',await page().executeJavaScript("document.title==='Fixture'"));
   pass('isolated web page',await page().executeJavaScript("typeof process==='undefined'&&typeof require==='undefined'&&typeof desk==='undefined'"));
   pass('sandbox',page().getLastWebPreferences().sandbox&&page().getLastWebPreferences().contextIsolation);
   pass('history strips query and fragment',snapshot().history[0]?.url===origin+'/left');
   await doAction('bookmark');pass('bookmark',snapshot().marks[0]?.url===origin+'/left');
   await doAction('visit',origin+'/slow');
   await until(()=>received.some(([_,u])=>u==='/slow'),'pending request');
   await sleep(80);
   pass('committed address while loading',now().url===url&&await ui("document.querySelector('#url').value")==url);
   page().stop();await until(()=>!now().loading,'stop navigation');
   pass('cancel keeps committed address',now().url===page().getURL()&&now().url===url);
   const shortcut=(key,flags)=>{let caught=false;shortcuts({preventDefault(){caught=true;}},{type:'keyDown',key,...flags});return caught;};
   if(process.platform==='darwin'){
     pass('word motion preserved',!shortcut('ArrowLeft',{alt:true})&&!shortcut('ArrowRight',{alt:true}));
     pass('text editing shortcuts preserved',['d','h','k'].every(key=>!shortcut(key,{control:true})));
   }
   let refused=false;
   certificateError({preventDefault(){}},page(),'https://fixture.invalid/image.png','',null,v=>{refused=!v;},false);
   pass('bad subresource does not hide page',refused&&!now().error&&now().url===url);
   await doAction('visit','https://outside.invalid/test');
   pass('blocked navigation retains page',!now().error&&now().url===url&&page().getURL()===url);
   await doAction('pageRecord');await doAction('pageCheck');
   pass('reference match',now().baseline?.outcome==='Sample matches');
   await page().executeJavaScript("document.querySelector('p').textContent='14 left'");await doAction('pageCheck');
   pass('reference detects change',now().baseline?.outcome==='Sample changed');
   await page().executeJavaScript("document.querySelector('p').textContent='13 left'");await doAction('pageForget');
   pass('method restriction',await page().executeJavaScript("fetch('/write',{method:'POST',body:'sample'}).then(()=>false,()=>true)")&&!received.some(([m])=>m==='POST'));
   await doAction('open',origin+'/right');await until(()=>!now().loading&&page()?.getURL()===origin+'/right','second tab');
   await doAction('split');pass('split',snapshot().paired&&[...tabs.values()].every(t=>t.view.getVisible()&&t.view.getBounds().width>200));
   const c=await doAction('compare');pass('comparison',c?.left[0]==='13 left'&&c?.right[0]==='12 left');
   await until(()=>ui("document.getElementById('split').ariaPressed==='true'"),'split controls');
   await ui("document.querySelector('[data-cmd=compare]').click()");
   await until(()=>ui("document.getElementById('contents').textContent.includes('13 left')"),'comparison sidebar');
   await ui("document.querySelector('[data-cmd=hide]').click()");
   pass('PDF',(await page().printToPDF({})).subarray(0,4).toString()==='%PDF');
   pass('screenshot',!(await captureVisible(page())).isEmpty());
   await doAction('private');await go(origin+'/secret');
   await doAction('setSave','Store');await doAction('bookmark');
   pass('private isolation',!JSON.stringify([snapshot().history,snapshot().marks,snapshot().sets]).includes('secret')&&snapshot().sets[0].tabs.length===2&&!page().session.isPersistent());
   await doAction('close');
   const good=now().url;
   await page().executeJavaScript("document.querySelector('a').click()").catch(()=>{});
   await until(()=>now().lastBlock==='Outside allowed sites','blocked redirect');
   pass('blocked redirect retains page',!now().error&&now().url===good&&page().getURL()===good);
   await doAction('open',origin+'/temporary');
   await until(()=>!now().loading&&page()?.getURL()===origin+'/temporary','self-closing fixture');
   const oldId=now().id;page().close({waitForBeforeUnload:false});
   await until(()=>!tabs.has(oldId),'view teardown');
   pass('closed web contents removed',!!page()&&page().getURL()===good);
   await doAction('close');await doAction('policy',{...settings,block:'127.0.0.1'});
   pass('new block closes existing view',!!now().error&&!now().view);
   await doAction('home');await doAction('setLoad','Store');
   pass('workspace obeys policy',!!now().error&&!now().view);
   if(process.argv.includes('--qb-test-public-site')){
    await doAction('policy',{...settings,httpsOnly:true,allow:'quorumproof.com'});
    await go('https://quorumproof.com/browser/');
    pass('public site',!now().error&&await page().executeJavaScript("document.querySelector('h1')?.innerText.includes('Quorum')"));
    pass('certificate',!!snapshot().cert?.fingerprint);
   }
  }finally{server.closeAllConnections();server.close();}
 }
 assert.deepEqual(errors,[]);return {ok:true,managed,tests,screenshot:fs.existsSync(file)?file:null,version:app.getVersion()};
};
