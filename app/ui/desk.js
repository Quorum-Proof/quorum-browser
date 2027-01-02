'use strict';
const $=id=>document.getElementById(id);
const run=(cmd,arg)=>window.desk.run(cmd,arg);
const paths={
 plus:'M12 5v14M5 12h14',private:'M5 11V8a7 7 0 0 1 14 0v3M4 11h16v10H4zM12 15v2',
 back:'M20 12H4m7-7-7 7 7 7',forward:'M4 12h16m-7-7 7 7-7 7',reload:'M20 4v6h-6m6 0a8.5 8.5 0 1 0 0 5',
 home:'M3 10 12 3l9 7v11h-6v-7H9v7H3z',shield:'M12 2 3 5v6q0 7 9 11 9-4 9-11V5zM8 11l3 3 5-6',
 star:'m12 2 3 6.5 7 1-5 5 1.2 7-6.2-3.3-6.2 3.3 1.2-7-5-5 7-1z',
 split:'M3 4h18v16H3zM12 4v16',compare:'M4 6h14l-4-4M20 18H6l4 4M4 12h16',download:'M12 3v12m-5-5 5 5 5-5M3 16v5h18v-5',
 panel:'M3 6h6m4 0h8M9 4h4v4H9zM3 17h11m4 0h3M14 15h4v4h-4z',menu:'M4 6h16M4 12h16M4 18h16',
 close:'M5 5l14 14M19 5 5 19',search:'M17 10a7 7 0 1 1-14 0 7 7 0 0 1 14 0zm-2 5 6 6',go:'M4 12h16m-7-7 7 7-7 7',
 bolt:'M14 2 4 14h7l-1 8 10-12h-7z',layers:'m12 2 10 5-10 5L2 7zM2 12l10 5 10-5M2 17l10 5 10-5',
 receipt:'M5 2h14v20l-4-3-3 3-3-3-4 3zM9 7h6M9 12h4',web:'M21 12a9 9 0 1 1-18 0 9 9 0 0 1 18 0zM3 12h18M12 3q-8 9 0 18 8-9 0-18',
 stop:'M6 6h12v12H6z',mute:'M11 4 6 9H2v6h4l5 5zM16 9l6 6m0-6-6 6'
};
function svg(key){
 const ns='http://www.w3.org/2000/svg',el=document.createElementNS(ns,'svg'),p=document.createElementNS(ns,'path');
 el.setAttribute('viewBox','0 0 24 24');el.setAttribute('aria-hidden','true');p.setAttribute('d',paths[key]);el.append(p);return el;
}
for(const el of document.querySelectorAll('[data-icon]')){
 el.append(svg(el.dataset.icon));if(el.ariaLabel)el.title=el.ariaLabel;
}
function node(tag,text='',cls=''){
 const el=document.createElement(tag);el.className=cls;el.textContent=text;return el;
}
function button(label,fn,cls=''){
 const b=node('button',label,cls);b.addEventListener('click',fn);return b;
}
const tab=()=>state.tabs.find(t=>t.id===state.active);
let state,section='',timer,sig='',tabSig='',quickSig='',focusAddress=false;
function notice(s){
 clearTimeout(timer);$('notice').hidden=false;$('notice').textContent=s;
 timer=setTimeout(()=>{$('notice').hidden=true;},4000);
}
function layout(){
 const rect=$('stage').getBoundingClientRect();
 document.body.classList.toggle('narrow',rect.width<760);
 run('area',{y:Math.round(rect.y),width:Math.floor(rect.width),height:Math.floor(rect.height)});
}
function hide(){
 $('side').hidden=true;section='';sig='';$('contents').replaceChildren();layout();
}
const names={checks:'Check page changes',history:'History',marks:'Bookmarks',sets:'Workspaces',runtime:'QuorumProof Runtime',privacy:'Privacy',policy:'Site controls',cert:'Connection',about:'About Quorum Browser',downloads:'Downloads',compare:'Comparison'};
function panel(key,result){
 const t=tab(),p=state.policy,content=$('contents'),m=state.managed;
 const prop={checks:[t.id,t.baseline,t.loading,t.error,t.home],history:state.history,marks:state.marks,sets:state.sets,downloads:state.downloads,
  runtime:[state.proofResult,state.checking,state.records,state.tied,state.copy,state.paired],cert:[state.cert,t.url,t.error,t.loading],privacy:[t.secret,state.blocked],policy:p};
 const next=key+JSON.stringify(prop[key]);
 if(next===sig&&key!=='compare')return;
 const before=key===section?content.scrollTop:0;
 sig=next;section=key;
 $('side').hidden=false;$('sideTitle').textContent=names[key];content.replaceChildren();
 const add=(...items)=>content.append(...items);
 const text=s=>add(node('p',s)),title=s=>add(node('h3',s)),info=s=>add(node('small',s));
 const btn=(label,fn)=>add(button(label,fn,'primary'));
 const row=(...items)=>{const r=node('div','','row');r.append(...items);add(r);};
 function line(label,fn,remove,desc){
   const a=node('div','','line'),b=button(label,fn);b.title=desc||label;a.append(b);
   if(remove){const x=button('Remove',remove);x.ariaLabel='Remove '+label;a.append(x);}
   add(a);
 }
 function field(label,el){const l=node('label',label);if(el.type==='checkbox')l.prepend(el);else l.append(el);add(l);return el;}
 if(key==='policy'){
   title(m?'Signed workspace policy':'Browsing rules');
   if(m){
    text(p.workspace+' · Valid until '+new Date(p.expires).toLocaleString());
    info((p.version?'Policy version '+p.version+'. An older one is refused. ':'')+(p.ownKey?'Signed with your company key '+p.signer+'.':'Signed by QuorumProof.')+(p.machine?' Set for this whole computer.':''));
   }
   const fields={},option=(k,label,value)=>{
     const check=node('input');check.type='checkbox';check.checked=value;check.disabled=m;
     fields[k]=field(label,check);
   };
   option('httpsOnly','Require HTTPS',p.httpsOnly);option('shields','Block known trackers',p.shields);
   info(state.trackerCount+' tracking domains and their subdomains');
   option('readOnly','Restrict request methods',p.readOnly);
   text(p.methodRules.length?'Allows GET, HEAD and OPTIONS, plus what the rules below open. Blocks WebSocket connections without a rule.':'Allows GET, HEAD and OPTIONS. Blocks WebSocket connections. A site can still change data with a GET request.');
   if(p.methodRules.length){
     title('Rules by path');
     for(const r of p.methodRules)info((r.effect==='block'?'Block ':'Allow ')+(r.method==='*'?'every method':r.method==='WS'?'live connection':r.method)+' '+(r.host||'')+r.path+(r.query?' with '+Object.entries(r.query).map(x=>x.join('=')).join(' and '):'')+(r.body?', only if every part is a read':''));
     text('A block always wins.');
   }
   option('downloads','Allow downloads',p.downloads);option('exportFiles','Allow PDF and image export',p.exportFiles);
   for(const [k,label] of [['allow','Allow only these domains'],['block','Always block']]){
    const input=node('textarea');input.placeholder='example.org';input.value=p[k].join('\n');input.disabled=m;
    fields[k]=field(label,input);
   }
   text('One domain per line, including its subdomains. Empty lists add no restrictions. Blocks take priority.');
   if(!m){
     const select=node('select');for(const name of ['DuckDuckGo','Google','Bing','Brave'])select.append(node('option',name));
     select.value=state.engine;fields.engine=field('Search provider',select);option('remember','Remember history',state.remember);
     text('Turning history off clears the list. Applying changes reloads open sites.');
     btn('Apply and reload',()=>run('policy',Object.fromEntries(Object.entries(fields).map(([k,v])=>[k,v.type==='checkbox'?v.checked:v.value]))));
   }
   row(button('Privacy details',()=>panel('privacy')));
 }else if(key==='privacy'){
   title(t.secret?'Private tab':m?'Managed workspace':'Personal browsing');
   text('Private tabs share a temporary session until the last one closes. Private pages stay out of history and saved workspaces. Sites and network operators can still see requests.');
   text('Quorum Browser denies device, location and notification permissions. Some sites may need features unavailable here.');
   info('Blocked requests this session · '+state.blocked);
   if(m)text('Managed events include hashed site origins, decisions, times and job IDs. Local activity records remain after the session. Private tabs are disabled.');
   else{
    if(state.volatileSites)text('Site storage and cookies are temporary in this Windows preview. They expire when the browser exits.');
    text('Personal history keeps host and path on this computer. Saved tabs and bookmarks include titles. Query strings and fragments are removed.');
    row(button('Clear site data',()=>run('clearData')),button('Clear history',()=>run('clearHistory')));
   }
   btn('Site controls',()=>panel('policy'));
 }else if(key==='sets'){
   if(m)text('Saving tabs is unavailable in this workspace.');
   else{
    text('Save all regular pages without query strings or fragments. A matching name replaces that workspace.');
    const entry=node('input');entry.type='text';entry.maxLength=50;entry.placeholder='Research';
    field('Workspace name',entry);const save=()=>{if(entry.value.trim())run('setSave',entry.value);else entry.focus();};
    entry.onkeydown=e=>{if(e.key==='Enter')save();};btn('Save workspace',save);
    for(const g of state.sets)line(g.name+' ('+g.tabs.length+')',()=>{hide();run('setLoad',g.name);},()=>run('setDelete',g.name));
   }
 }else if(key==='marks'||key==='history'){
   const items=state[key];
   if(!items.length)text(m?'Unavailable in this workspace.':key==='marks'?'Use the star beside the address to save a page.':'No pages recorded.');
   if(items.length&&key==='history')btn('Clear history',()=>run('clearHistory'));
   for(const item of items)line(key==='history'?item.url:item.title,()=>visit(item.url),key==='marks'?()=>run('forget',item.url):null,item.url);
 }else if(key==='downloads'){
   if(!state.downloads.length)text('No downloads this session.');
   if(!p.downloads||t.secret)info('Downloads are disabled here.');
   for(const f of state.downloads){title(f.name);info(f.state+' · '+Math.round(f.received/1024)+' KB received');
     if(['progressing','downloading','interrupted'].includes(f.state))btn('Cancel',()=>run('downloadCancel',f.id));
   }
 }else if(key==='cert'){
   title(t.home?'Built-in page':t.error?'Page unavailable':t.loading?'Connecting':t.url.startsWith('https:')?'HTTPS':'Connection is not encrypted');
   if(t.url)info(new URL(t.url).origin);
   if(t.error)text(t.error);
   const c=state.cert;
   if(c){
    title('Last verified certificate for this host');text(c.subject||'No subject name');info('Issued by '+c.issuer);
    info(new Date(c.from*1000).toLocaleDateString()+' to '+new Date(c.until*1000).toLocaleDateString());info('Fingerprint '+c.fingerprint);
   }else if(t.url.startsWith('https:')&&!t.error)text('No certificate details recorded for this host yet.');
   text('Chromium checks site certificates. A valid connection does not establish that a business is trustworthy.');
   btn('Site controls',()=>panel('policy'));
 }else if(key==='runtime'){
   if(!m){
     title('Managed browsing for teams');text('The standalone browser is open source. QuorumProof offers managed workspaces with signed site rules, local activity records and verified jobs as a paid service.');
     btn('Explore the managed pilot',()=>visit('https://quorumproof.com/browser/#pilot'));
     title('Try the public exercise');text('Reserve kits, change the outcome and see which step catches the missing one.');
     btn('Run in this tab',()=>cmd('test'));
   }else{
     title(p.workspace);info('Signed policy · expires '+new Date(p.expires).toLocaleString());
     if(state.stock){
      text('Run an offline stock check. Only the sample quantity travels to Runtime. You approve each run.');
      const q=node('input');q.type='number';q.min=1;q.max=23;q.required=true;q.value=state.proofResult?.quantity||11;
      field('Kits to reserve',q);
      const go=button(state.checking?'Checking…':'Review and run',()=>{if(q.reportValidity())run('runtime',q.valueAsNumber);},'primary');go.disabled=state.checking;add(go);
     }
     const r=state.proofResult;
     if(r){title('Runtime receipt');text('The pinned connector reported a verified job. Expected '+r.expected+' kits. The changed page showed '+r.observed+'.');info(r.job);info(r.hash);}
     if(state.checks.length){
      title('Tie these pages to the books');
      text('Open the two systems side by side. The check asks what the books hold for every amount, date and number on both pages, then compares screen and books.');
      for(const c of state.checks){const b=button(state.checking?'Checking…':c.title,()=>run('tieOut',c.id),'primary');b.disabled=state.checking||!state.paired;add(b);}
      if(!state.paired)info('Choose Split with two pages open to use this.');
      const x=state.tied;
      if(x){
       add(node('p',x.ties?'Screens and books agree':x.broken?x.broken+' of '+x.values+' values do not tie':'The check itself did not pass','value'+(x.ties?'':' negative')));
       info(x.title+' · '+x.values+' values · '+x.job);
       if(x.outside)info(x.outside+' other values on these pages are outside this check');
       if(!x.complete)add(node('div','Part of these pages could not be read. This covers only the values listed in the receipt.','panelCard warn'));
       if(x.ties!==x.passed&&!x.broken)add(node('div','QuorumProof Runtime found a problem in the books that is not on these pages.','panelCard warn'));
       for(const r of x.rows){
        const card=node('div','','panelCard'),g=node('div','','sides');
        card.append(node('b',[r.key.replaceAll('|','-'),r.line&&'line '+r.line,WORDS[r.field]||r.field].filter(Boolean).join(' · ')),node('span',r.why.join('. ')+'.','negative'));
        for(const [k,v] of [['Left screen',r.left],['Left books',r.books.left],['Right screen',r.right],['Right books',r.books.right]])g.append(node('small',k),node('span',spell(v,r.field)));
        card.append(g);add(card);
       }
       btn('Save receipt',()=>run('tieSave'));
      }
     }
     title('Local activity');text('Check the sequence of '+state.records+' linked records for internal consistency. This local check cannot prove that a complete file was retained.');
     btn('Check local records',async()=>notice(await run('verify')?'Sequence verified.':'Could not verify records.'));
     info(state.head);
     const o=state.copy;
     if(o)add(node('div',o.behind?'Your company log system is not receiving records. '+o.waiting+' are waiting.'+(o.error?' '+o.error+'.':''):o.waiting?o.waiting+' records are on their way to your company log system.':'Your company log system has all '+o.sent+' records. Only hashes, times and action names are sent.','panelCard'+(o.behind?' warn':'')));
     for(const v of state.events.slice(0,12))info(new Date(v.at).toLocaleTimeString()+' · '+v.action+' '+v.detail);
   }
 }else if(key==='checks'){
   title('Has the text changed?');
   text('Record a reference, make a change on the page or reload it, then check again. The reference stays in this tab until you leave the address or close it.');
   if(t.home||t.error||t.secret)text('Choose a regular web page first.');
   else if(t.loading)text('Waiting for the page to load.');
   else{
     if(t.baseline){
       add(node('p',t.baseline.outcome,'value'+(t.baseline.outcome==='Sample changed'?' negative':'')));
       info('Reference saved at '+new Date(t.baseline.at).toLocaleTimeString());
       if(t.baseline.checked)info('Last check at '+new Date(t.baseline.checked).toLocaleTimeString());
       if(t.baseline.limited)text('The page exceeded the sample limit.');
       for(const line of t.baseline.unread||[])add(node('div','Not covered by this check. '+line,'panelCard warn'));
       btn('Check now',()=>run('pageCheck'));
       row(button('Replace reference',()=>run('pageRecord')),button('Forget',()=>run('pageForget')));
       info('Reference SHA-256 '+t.baseline.digest);
     }else btn('Record reference',()=>run('pageRecord'));
     text('Only a fingerprint of the first 150,000 characters is kept. It covers visible text, field values and frames from the same site. Images, drawings and changes in a database can go undetected.');
   }
 }else if(key==='compare'&&result){
   const v=result.typed,n=v.compared;
   add(node('p',result.verdict==='match'?'Values match':result.verdict==='different'?v.count+(v.count===1?' difference':' differences'):'Not fully checked','value'+(result.verdict==='match'?'':' negative')));
   info(n.cells+' values in '+n.rows+' rows and '+n.fields+' labelled values compared');
   for(const w of [...result.warnings,...v.unpaired])add(node('div',w,'panelCard warn'));
   const stopped=result.refused.flatMap((list,i)=>list.map(r=>[i?'Right page':'Left page',r]));
   for(const [side,r] of stopped){const card=node('div','','panelCard warn');card.append(node('b',r.method?r.method+' '+r.host+r.path:'Not listed one by one'),node('span','Stopped. '+r.reason+'.'),node('small',side+(r.count>1?' · '+r.count+' times':'')));add(card);}
   for(const d of v.discrepancies.slice(0,80)){
    const card=node('div','','panelCard');
    card.append(node('b',[d.key,d.field].filter(Boolean).join(' · ')||'Value'),node('span',d.what,'negative'));
    if(d.left||d.right){const g=node('div','','sides');g.append(node('small','Left'),node('span',d.left||'Blank'),node('small','Right'),node('span',d.right||'Blank'));card.append(g);}
    add(card);
   }
   if(v.count>80)info((v.count-80)+' more differences are not listed here');
   for(const s of v.notes)info(s);
   for(const [side,list] of [['left',v.only.left],['right',v.only.right]])if(list.length)info('Only on the '+side+' page, so not compared: '+list.join(', '));
   btn('Compare again',()=>cmd('compare'));
   const fold=node('details'),into=(tag,s,c)=>fold.append(node(tag,s,c));
   fold.open=!n.cells&&!n.fields;fold.append(node('summary',result.same?'Same text on both pages':result.added+result.removed?'Lines of text that differ':'Line order changed'));
   into('p','The first 150,000 characters per page are compared locally. Up to 30 lines per side are shown.');if(result.limited)into('small','At least one page was truncated.');
   for(const [i,k] of ['left','right'].entries()){
    into('h3',(i?'Right':'Left')+' · '+result.names[i]);into('small',(i?result.added:result.removed)+' unmatched lines');for(const value of result[k])into('div',value.replaceAll('\t','  '),'panelCard');
   }
   add(fold);
 }else if(key==='about'){
   title('Quorum Browser '+state.version);info('Chromium '+state.chromium);text('Developer preview. Check the project page for updates. This build does not update itself.');
   btn('Project and releases',()=>visit('https://github.com/Quorum-Proof/quorum-browser'));
   title('Shortcuts');text('Hold Command on Mac or Control on Windows and Linux.');
   for(const s of ['L   Address','T   New tab','Shift T   Reopen closed page','W   Close tab','D   Bookmark','F   Find text','Shift D   Split two pages','P   Save PDF','Shift S   Save screenshot','J   Downloads','1 to 9   Choose tab'])info(s);
   if(!m)info('Shift P   Private tab');
   title('Compare two pages');text('Open two sites, select Split, then Compare. Select either half to use its page controls.');
 }
 content.scrollTop=before;layout();
}
// Values as a finance reader expects them. Identifiers stay as they are.
const WORDS={amount:'Amount',qty:'Quantity',price:'Price',debit:'Debit',credit:'Credit',date:'Date',due:'Due date',customer:'Customer',vendor:'Vendor',account:'Account',item:'Item','open total':'Open balance','invoice total':'Invoice total','order count':'Orders','last entry':'Last entry','total amount':'Total amount','total debit':'Total debit','total credit':'Total credit'};
function spell(v,field){
 if(v===null)return 'Not there';
 const m=/^(-?)(\d+)(?:\.(\d+))?(?: (.+))?$/.exec(v);
 if(!m||/customer|vendor|account|item|entry/.test(field))return v.replaceAll('|','-');
 return m[1]+m[2].replace(/\B(?=(\d{3})+$)/g,',')+(m[3]||m[4]?.length===3?'.'+(m[3]||'').padEnd(2,'0'):'')+(m[4]?' '+m[4]:'');
}
function visit(value){
 if(!value?.trim())return;
 hide();$('search').value='';$('url').blur();run('visit',value);
}
function find(previous=false,again=false){
 run('find',{text:$('needle').value,previous,again});if(!$('needle').value)$('count').textContent='';
}
function endFind(){
 $('find').hidden=true;$('needle').value='';find();layout();
}
function focusField(el){window.focus();el.focus();el.select();}
async function cmd(key,arg){
 if(!state)return;
 if(key==='hide')return hide();
 if(key==='compare'){const value=await run('compare');if(value&&state.paired)panel(key,value);return;}
 if(Object.hasOwn(names,key))return panel(key);
 if(key==='test')return visit('https://quorumproof.com/browser/');
 if(key==='go')return visit($('search').value);
 if(key==='find'){$('find').hidden=false;layout();focusField($('needle'));return;}
 if(key==='address'){focusAddress=!tab().home;focusField($('url'));return;}
 if(key==='next'||key==='prev')return find(key==='prev',true);
 if(key==='endFind')return endFind();
 if(key==='escape'){
   if(!$('find').hidden)endFind();else if(section)hide();else{$('url').value=tab().url;$('url').blur();}return;
 }
 return run(key,arg);
}
function paint(next){
 const was=state,prev=state&&tab();state=next;
 const t=tab();if(!t)return;
 const switched=!prev||prev.id!==t.id;
 if(switched){
  $('search').value='';if(!$('find').hidden)endFind();if(prev?.secret!==t.secret)hide();
 }
 if(section==='compare'&&(!state.paired||state.paired!==was.paired||state.tabs.some(x=>(x.id===state.active||x.id===state.paired)&&(x.error||x.loading||was.tabs.find(y=>x.id===y.id)?.url!==x.url))))hide();
 if(switched||document.activeElement!==$('url')||t.url!==prev?.url)$('url').value=t.url;
 $('back').disabled=!t.back;$('forward').disabled=!t.forward;
 $('reload').replaceChildren(svg(t.loading?'stop':'reload'));$('reload').title=$('reload').ariaLabel=t.loading?'Stop':'Reload';
 $('home').hidden=!t.home;$('problem').hidden=!t.error;$('why').textContent=t.error;
 $('trust').classList.toggle('caution',!!t.error||t.url.startsWith('http:'));
 $('division').hidden=!state.paired;$('split').ariaPressed=String(!!state.paired);
 $('star').disabled=t.home||!!t.error||t.secret||state.managed;
 const u=t.url.split(/[?#]/)[0];$('star').ariaPressed=String(state.marks.some(x=>x.url===u));
 $('mode').querySelector('span').textContent=state.managed?'Managed':t.secret?'Private':'Personal';
 $('eyebrow').textContent=state.managed?'Managed workspace':t.secret?'Private tab':'Your browser';
 $('rt-label').textContent=state.managed?'Run a verified check':'Managed verification';
 $('tag').textContent=t.secret?'Temporary tabs share a session until you close them all.':'“Success” is a bold claim. Check it.';
 document.querySelector('[data-cmd=private]').hidden=state.managed;
 document.querySelector('[data-cmd=new]').title=t.secret?'New regular tab':'New tab';
 $('search').placeholder=state.managed?'Enter an allowed website':'Search '+state.engine+' or enter a website';
 const k=JSON.stringify([state.tabs.map(x=>[x.id,x.title,x.loading,x.secret,x.muted,x.error]),state.active,state.paired]);
 if(k!==tabSig){
   tabSig=k;$('tabs').replaceChildren();
   for(const x of state.tabs){
    const wrap=node('div','','tab'+(x.id===state.active?' selected':'')+(x.id===state.paired?' paired':''));
    const b=button('',()=>run('tab',x.id),'tabName');b.setAttribute('role','tab');b.ariaSelected=String(x.id===t.id);
    b.title=(x.secret?'Private · ':'')+(x.url||x.title);b.ariaLabel=(x.secret?'Private · ':'')+x.title;
    b.append(svg(x.secret?'private':x.muted?'mute':x.loading?'reload':'web'),node('span',x.error?'Blocked or unavailable':x.title));
    const close=button('',()=>run('close',x.id),'x');close.ariaLabel='Close '+x.title;close.append(svg('close'));
    wrap.onauxclick=e=>{if(e.button===1)run('close',x.id);};wrap.append(b,close);$('tabs').append(wrap);
   }
   $('tabs').querySelector('.selected')?.scrollIntoView({inline:'nearest',block:'nearest'});
 }
 const key=JSON.stringify([state.marks.slice(0,4),t.secret]);
 if(key!==quickSig){quickSig=key;$('quick').replaceChildren();if(!t.secret)for(const x of state.marks.slice(0,4))$('quick').append(button(x.title.slice(0,30),()=>visit(x.url)));}
 if(section&&section!=='compare')panel(section);
 if(focusAddress&&t.home){focusAddress=false;focusField($('url'));}
}
document.addEventListener('click',e=>{const b=e.target.closest('button[data-cmd]');if(b)cmd(b.dataset.cmd);});
for(const id of ['url','search'])$(id).onkeydown=e=>{if(e.key==='Enter'&&!e.isComposing)visit($(id).value);};
$('url').onfocus=()=>$('url').select();
$('url').onblur=()=>{if(state)$('url').value=tab().url;};
$('needle').oninput=()=>find();
$('needle').onkeydown=e=>{if(e.key==='Enter')find(e.shiftKey,true);};
window.desk.onNotice(notice);window.desk.onShortcut(({cmd:key,arg})=>cmd(key,arg));
window.desk.onMatches(([n,total])=>{$('count').textContent=n+' / '+total;});
window.desk.onState(paint);
new ResizeObserver(layout).observe($('stage'));
run('init').then(s=>{if(!state)paint(s);layout();});
