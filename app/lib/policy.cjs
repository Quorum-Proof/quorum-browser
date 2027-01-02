'use strict';
const fs = require('node:fs');
const path = require('node:path');
const crypto = require('node:crypto');
const {domainToASCII} = require('node:url');
const hash = data => crypto.createHash('sha256').update(data).digest('hex');
const engines = Object.freeze({DuckDuckGo:'https://duckduckgo.com/?q=', Google:'https://www.google.com/search?q=', Bing:'https://www.bing.com/search?q=', Brave:'https://search.brave.com/search?q='});
const trackers = ['doubleclick.net','google-analytics.com','googletagmanager.com','googlesyndication.com','connect.facebook.net','hotjar.com','clarity.ms','segment.io','scorecardresearch.com','adsrvr.org','fullstory.com','mixpanel.com','adnxs.com','analytics.tiktok.com'];
function hostName(str) {
  if(typeof str!=='string'||str.length>254||!/^[a-z0-9.-]+$/i.test(str))throw Error('Use a domain without a scheme or path.');
  const name = domainToASCII(str.toLowerCase().replace(/\.$/,''));
  if(!name || !name.split('.').every(x=>/^[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?$/.test(x)))throw Error('Invalid site name.');
  return name;
}
const matches = (host,suffix) => host===suffix || host.endsWith('.'+suffix);
function destination(s, engine='DuckDuckGo'){
  if(typeof s!=='string' || !s.trim() || s.length>8192 || /[\x00-\x1F\x7F]/.test(s)) throw Error('Enter an address or search term.');
  s=s.trim();
  if(!/^https?:\/\//i.test(s)){
    if(/^(localhost|\[[0-9a-f:]+\]|[\w.-]+):\d+(?:[/?#]|$)/i.test(s))s='https://'+s;
    else if(/^[a-z][\w+.-]*:/i.test(s) || s.startsWith('//'))throw Error('Only web addresses can open here.');
    else if(!/\s/.test(s) && /^(?:localhost(?:[/?#]|$)|[^/?#]+\.[^/?#]+|\[[a-f0-9:]+\])/i.test(s))s='https://'+s;
    else s=(Object.hasOwn(engines,engine)?engines[engine]:engines.DuckDuckGo)+encodeURIComponent(s);
  }
  const u=new URL(s);
  if(!['https:','http:'].includes(u.protocol)||u.username||u.password)throw Error('Use a plain HTTP or HTTPS address without credentials.');
  return u.href;
}
function historyURL(raw) {
  try {
    const u=new URL(raw);
    if(u.username||u.password||!['https:','http:'].includes(u.protocol))return null;
    u.search='';u.hash='';return u.href.length<=2048?u.href:null;
  }catch{return null;}
}
// Rules by method and path. Business systems send many reads as POST and a few
// writes as GET, so the method alone does not say what a request does.
//   {method:'GET', path:'/ap/post-invoice*', effect:'block'}
//   {method:'POST', path:'*/$batch', effect:'allow', body:'odata-batch'}
// A block rule always wins. An allow rule only matters in read-only mode, where it
// opens one POST path or one live connection. With body it also has to find
// nothing but reads inside the request.
const METHODS=['GET','HEAD','OPTIONS','POST','PUT','PATCH','DELETE','WS','*'];
const SAFE=['GET','HEAD','OPTIONS'];
const OVERRIDE=/^(?:x-http-method(?:-override)?|x-method-override|_method)$/i;
const GRAPHQL=/^(?:query|mutation|operationname|operation|variables|extensions)(?:\[.*)?$/i;
function methodRule(r){
  if(!r||typeof r!=='object'||Array.isArray(r))throw Error('Invalid method rule.');
  for(const k of Object.keys(r))if(!['method','path','effect','host','query','body','note'].includes(k))throw Error('Unknown method rule field.');
  const method=typeof r.method==='string'?r.method.toUpperCase():'';
  if(!METHODS.includes(method))throw Error('Invalid method in a method rule.');
  if(!['allow','block'].includes(r.effect))throw Error('A method rule must allow or block.');
  if(r.effect==='allow'&&!['POST','WS',...SAFE].includes(method))throw Error('Only a POST read or a live connection can be allowed.');
  if(typeof r.path!=='string'||!/^[/*][A-Za-z0-9\-._~/*$@:+!,=()']{0,200}$/.test(r.path))throw Error('Invalid path in a method rule.');
  if(r.note!==undefined&&(typeof r.note!=='string'||r.note.length>120))throw Error('Invalid note in a method rule.');
  const out={method,path:r.path,effect:r.effect};
  if(r.host!==undefined)out.host=hostName(r.host);
  if(r.query!==undefined){
    const q=r.query&&typeof r.query==='object'&&!Array.isArray(r.query)?Object.entries(r.query):[];
    if(!q.length||q.length>4||q.some(([k,v])=>!/^[\w.$-]{1,64}$/.test(k)||typeof v!=='string'||!/^[\w.$*-]{1,64}$/.test(v)))throw Error('Invalid query in a method rule.');
    out.query=Object.freeze(Object.fromEntries(q));
  }
  if(r.body!==undefined){
    if(!['odata-batch','graphql'].includes(r.body)||r.effect!=='allow'||method!=='POST')throw Error('A body check needs an allowed POST and a known format.');
    out.body=r.body;
  }
  if(r.note)out.note=r.note;
  return Object.freeze(out);
}
function methodRules(list){
  if(!Array.isArray(list)||list.length>64)throw Error('Use at most 64 method rules.');
  return Object.freeze(list.map(methodRule));
}
// A policy may carry rules that nobody checked yet. Bad ones close the door.
const checked=new WeakMap(),patterns=new WeakMap();
function rulesOf(policy){
  const list=policy.methodRules;
  if(list===undefined)return [];
  if(!list||typeof list!=='object')return null;
  if(!checked.has(list)){let v=null;try{v=methodRules(list);}catch{}checked.set(list,v);}
  return checked.get(list);
}
function pattern(rule){
  if(!patterns.has(rule))patterns.set(rule,new RegExp('^'+(rule.effect==='block'?rule.path.replace(/\/(?:\.?\/)+/g,'/'):rule.path).replace(/[.+?^${}()|[\]\\]/g,'\\$&').replace(/\*/g,'[\\s\\S]*')+'$',rule.effect==='block'?'i':''));
  return patterns.get(rule);
}
// One way to write a path: no empty or dot parts. Servers differ on whether ;x belongs
// to a part, and some drop dots and spaces at the end of one or stop at a zero byte.
function tidyPath(p,params,ends){
  const out=[];
  for(let s of p.replace(/\\/g,'/').split('/')){
    if(params)s=s.split(';')[0];
    if(ends&&s!=='.'&&s!=='..'){s=s.split('\0')[0];let n=s.length;while(n&&/[\s.]/.test(s[n-1]))n--;s=s.slice(0,n);}
    if(s==='..')out.pop();else if(s&&s!=='.')out.push(s);
  }
  return '/'+out.join('/');
}
// A lone % is text. Everything else that can be read is, also the old %u006f form.
const unescaped=p=>{try{return decodeURIComponent(p);}catch{return p.replace(/%u([0-9a-f]{4})|%([0-7][0-9a-f])/gi,(_,u,x)=>String.fromCharCode(parseInt(u||x,16)));}};
// Every way a server could read this path, each with and without a slash at the end.
// Null when it cannot be read at all, or is longer than servers take.
function pathReadings(u){
  const out=new Set();let p=u.pathname;
  if(p.length>LONGEST)return null;
  try{decodeURIComponent(p);}catch{return null;}
  for(let i=0;i<4;i++){
    for(const form of new Set([p,p.normalize('NFKC')]))for(const params of [true,false])for(const ends of [true,false]){
      const t=tidyPath(form,params,ends);out.add(t);if(t!=='/')out.add(t+'/');
    }
    const next=unescaped(p);
    if(next===p)return [...out];
    p=next;
  }
  return null;
}
// The one plain spelling that an allow rule may match.
function plainPath(u){
  if(u.pathname.length>LONGEST)return null;
  try{
    const parts=u.pathname.split('/').map(decodeURIComponent);
    return parts.slice(1,-1).includes('')||parts.some(s=>/[/\\;%\x00-\x1f]/.test(s)||s==='.'||s==='..')?null:parts.join('/');
  }catch{return null;}
}
// A block rule also looks at the same names sent as a form, because many servers mix the two.
function hasQuery(rule,u,every,body){
  const sent=[...u.searchParams,...(rule.query&&!every&&typeof body==='string'?new URLSearchParams(body):[])];
  return !rule.query||Object.entries(rule.query).every(([k,v])=>{
    const got=sent.filter(([n])=>n.trim().toLowerCase()===k.toLowerCase()).map(([,x])=>x.trim().toLowerCase());
    return got.length>0&&got[every?'every':'some'](x=>v==='*'||x===v.toLowerCase());
  });
}
const onHost=(rule,h)=>!rule.host||matches(h,rule.host);
// Two equal names in one object can be read either way, so that text is refused. Some
// servers ignore case in names, so the same goes for query beside Query.
const fold=s=>s.normalize('NFKC').toLowerCase();
function strictJSON(text){
  const v=JSON.parse(text);
  const written=[...text.matchAll(/"(?:[^"\\]|\\.)*"\s*(:)?/g)].filter(m=>m[1]).length;
  const count=x=>{
    if(x&&typeof x==='object'&&!Array.isArray(x)&&new Set(Object.keys(x).map(fold)).size!==Object.keys(x).length)throw Error('Repeated name.');
    return total(x);
  };
  const total=x=>x&&typeof x==='object'?Object.values(x).reduce((n,y)=>n+count(y),Array.isArray(x)?0:Object.keys(x).length):0;
  if(count(v)!==written)throw Error('Repeated name.');
  return v;
}
// The names a server acts on have to be written the usual way.
const spelled=(o,...names)=>!!o&&typeof o==='object'&&Object.keys(o).every(k=>names.includes(k)||!names.some(n=>fold(n)===fold(k)));
// The requests inside an OData batch, or null unless every part is a plain read.
// The real boundary is in a header we do not see, so a part may hold nothing after
// its own headers. Anything there could be another request to the server.
function batchReads(body,u){
  const text=body.replace(/\r\n/g,'\n').trimStart(),reads=[];
  if(/[\x00-\x08\x0b-\x1f]/.test(text))return null;
  // headers are [name, value]. A part may not name another host than the one it is sent to.
  const add=(method,target,headers)=>{
    if(!/^(?:GET|HEAD)$/.test(method)||headers.some(([k,v])=>OVERRIDE.test(k)||/^host$/i.test(k)&&String(v).trim().toLowerCase()!==u.host))return false;
    try{
      const x=new URL(target,u);
      if([...x.searchParams.keys()].some(k=>OVERRIDE.test(k)))return false;
      reads.push([method,x]);
      // Some servers read /Invoices inside a batch from the service, not from the host.
      if(/^\/(?!\/)/.test(target))reads.push([method,new URL('.'+target,u)]);
      return true;
    }catch{return false;}
  };
  if(text.startsWith('{')){
    let o,list;try{o=strictJSON(text);list=o.requests;}catch{return null;}
    return spelled(o,'requests')&&Array.isArray(list)&&list.length&&list.every(r=>spelled(r,'method','url','headers')&&typeof r.url==='string'&&add(String(r.method).toUpperCase(),r.url,Object.entries(r.headers||{})))?reads:null;
  }
  const mark=text.includes('\n')?text.slice(0,text.indexOf('\n')).trimEnd():'';
  if(!/^--[^\n]{1,200}$/.test(mark))return null;
  const parts=('\n'+text).split('\n'+mark).slice(1),end=parts.pop();
  if(!parts.length||!/^--\s*$/.test(end))return null;
  // A line that starts with two dashes could be the real boundary, so no header may.
  const headers=lines=>lines.every(l=>/^[A-Za-z][\w-]*:/.test(l));
  for(const part of parts){
    if(!/^[ \t]*\n/.test(part))return null;
    const [head,request='']=part.replace(/^[ \t]*\n/,'').split(/\n\n([\s\S]*)/);
    if(!headers(head.split('\n')))return null;
    const [top,after='']=request.split(/\n\n([\s\S]*)/),[first,...rest]=top.trimEnd().split('\n'),m=/^([A-Z]+) (\S+)(?: HTTP\/1\.[01])?\s*$/.exec(first);
    if(!/^content-type:[ \t]*application\/http[ \t]*(?:;|$)/im.test(head)||after.trim()||!headers(rest)||!m||!add(m[1],m[2],rest.map(l=>[l.split(':')[0].trim(),l.slice(l.indexOf(':')+1)])))return null;
  }
  return reads;
}
function graphqlReads(body){
  let v;try{v=strictJSON(body);}catch{return false;}
  const list=Array.isArray(v)?v:[v];
  return list.length>0&&list.every(o=>{
    if(typeof o?.query!=='string'||!spelled(o,'query','operationName','variables','extensions'))return false;
    // Strings and comments go first, so words inside them are not mistaken for operations.
    // \""" does not end a block string. A quote left over means we read it differently than a server would.
    const s=o.query.replace(/"""(?:\\"""|(?!\\?""")[\s\S])*"""|"(?:\\.|[^"\\\n\r])*"|#[^\n\r]*/g,' ');
    if(s.includes('"'))return false;
    let depth=0,top='';
    for(const c of s){if('{(['.includes(c)){if(!depth)top+=c==='{'?' { ':' ';depth++;}else if('})]'.includes(c)){if(--depth<0)return false;}else if(!depth)top+=c;}
    const words=top.match(/[A-Za-z_]\w*|\{/g)||[];
    return depth===0&&/^(?:query|fragment|\{)$/.test(words[0]||'')&&!words.some(w=>w==='mutation'||w==='subscription');
  });
}
// The methods a server could run for this one. HEAD runs the GET handler, and so does a
// live connection to an address that has none. OData has two names for a change.
const ACTS={HEAD:['GET'],WS:['GET'],MERGE:['PATCH'],PATCH:['MERGE']};
const acts=m=>[m,...(Object.hasOwn(ACTS,m)?ACTS[m]:[])];
// Methods named in the address or the body, which many frameworks obey on a POST.
function overrides(u,body){
  const out=[];
  const take=(k,v)=>{if(OVERRIDE.test(k.trim())&&typeof v==='string'&&v.trim())out.push(v.trim().toUpperCase());};
  for(const [k,v] of u.searchParams)take(k,v);
  if(typeof body==='string'&&/method|\\u/i.test(unescaped(body))){
    for(const [k,v] of new URLSearchParams(body))take(k,v);
    try{const o=JSON.parse(body);if(o&&typeof o==='object')for(const [k,v] of Object.entries(o))take(k,v);}catch{}
    for(const m of body.matchAll(/name\s*=\s*"?([\w-]{1,40})"?/gi)){
      if(!OVERRIDE.test(m[1]))continue;
      const after=body.slice(m.index,m.index+2000),at=/\r?\n\r?\n/.exec(after);if(at)take(m[1],after.slice(at.index+at[0].length).split(/[\r\n]/)[0]);
    }
  }
  return out;
}
// Requests carried inside a body, whatever they do. Anything that looks like one counts.
// Null when there are more, or longer ones, than a real batch holds. The page writes this
// text, so every step goes through it once.
const MOST=4000,LONGEST=8192;
const VERBS=new Set(['GET','HEAD','OPTIONS','POST','PUT','PATCH','MERGE','DELETE']);
function carried(body,u){
  const out=[],extra=new Set();
  const add=(method,target)=>{
    if(out.length>MOST||target.length>LONGEST)return false;
    for(const t of /^\/(?!\/)/.test(target)?[target,'.'+target]:[target])try{out.push([String(method).toUpperCase(),new URL(t,u)]);}catch{}
    return true;
  };
  const rename=v=>{const m=String(v).trim().toUpperCase();if(VERBS.has(m))extra.add(m);};
  for(const raw of body.split(/[\r\n]+/)){
    const line=raw.trim(),at=line.search(/[ \t:]/);
    if(at<1)continue;
    const word=line.slice(0,at);
    if(VERBS.has(word.toUpperCase())&&line[at]!==':'){
      let target=line.slice(at).trim();
      const last=Math.max(target.lastIndexOf(' '),target.lastIndexOf('\t'));
      if(last>0&&/^HTTP\/[\d.]{1,8}$/i.test(target.slice(last+1)))target=target.slice(0,last).trim();
      if(!add(word,target))return null;
    }else if(OVERRIDE.test(word)){const rest=line.slice(at).trim();if(rest[0]===':')rename(rest.slice(1));}
  }
  const get=(o,name)=>Object.entries(o).filter(([k])=>fold(k)===name).map(([,v])=>v);
  let lists=[];try{const o=JSON.parse(body);if(o&&typeof o==='object')lists=get(o,'requests').filter(Array.isArray);}catch{}
  for(const r of lists.flat())if(r&&typeof r==='object'){
    for(const x of get(r,'headers'))if(x&&typeof x==='object')for(const [k,v] of Object.entries(x))if(OVERRIDE.test(k))rename(v);
    for(const url of get(r,'url'))if(typeof url==='string')for(const m of get(r,'method'))if(!add(m,url))return null;
  }
  return out.flatMap(([m,x])=>[m,...extra].map(k=>[k,x]));
}
function blockedBy(rules,method,u,h,body){
  const all=rules.filter(r=>r.effect==='block'&&onHost(r,h));
  if(!all.length)return '';
  const methods=new Set([method,...overrides(u,body)].flatMap(acts)),list=all.filter(r=>r.method==='*'||methods.has(r.method));
  if(list.length){
    const paths=pathReadings(u);
    if(!paths)return 'Unreadable request path';
    if(list.some(r=>paths.some(p=>pattern(r).test(p))&&hasQuery(r,u,false,body)))return 'Blocked by method rule';
  }
  // A body nobody could read may name the blocked method, or hold the value a rule asks for.
  if(body===null&&method==='POST'&&all.some(r=>!SAFE.includes(r.method)&&r.method!=='WS'&&(pathReadings(u)||[]).some(p=>pattern(r).test(p))))return 'Request body could not be checked';
  if(SAFE.includes(method)||method==='WS'||body===undefined)return '';
  // A batch can carry the very request that the rule is about.
  if(typeof body!=='string')return pathReadings(u)?.some(p=>/\$batch$/i.test(p))===false?'':'Request body could not be checked';
  const inside=carried(body,u);
  if(!inside)return 'Request body could not be checked';
  return inside.some(([m,x])=>blockedBy(rules,m,x,x.hostname.toLowerCase().replace(/\.$/,'')))?'Blocked by method rule':'';
}
// Whether the policy judges a request by its method, so that a header may not change it.
const methodsMatter=policy=>policy.readOnly||(rulesOf(policy)||[{effect:'block'}]).some(r=>r.effect==='block');
// Empty when an allow rule opens this request.
function opened(rules,method,u,h,body){
  const p=plainPath(u);
  if(p===null||[...u.searchParams.keys()].some(k=>OVERRIDE.test(k)))return 'Read-only method policy';
  const list=rules.filter(r=>r.effect==='allow'&&r.method===method&&onHost(r,h)&&pattern(r).test(p)&&hasQuery(r,u,true));
  if(!list.length)return 'Read-only method policy';
  if(overrides(u,body).some(m=>!SAFE.includes(m)&&m!=='POST'))return 'Request body holds a write';
  if(body===null)return 'Request body could not be checked';
  if(list.some(r=>!r.body))return '';
  if(typeof body!=='string')return 'Request body could not be checked';
  for(const r of list){
    // Some servers run the operation in the address and ignore the one in the body.
    if(r.body==='graphql'){if(![...u.searchParams.keys()].some(k=>GRAPHQL.test(k))&&graphqlReads(body))return '';continue;}
    const reads=batchReads(body,u);
    if(reads)return reads.map(([m,x])=>x.origin!==u.origin?'Batch reaches another site':blockedBy(rules,m,x,h)).find(Boolean)||'';
  }
  return 'Request body holds a write';
}
// Reads that common business systems send as POST. Add block rules for the pages in
// your own system that change data on a GET, and pair both with a read-only role
// there. A path rule cannot know what a server does with a request.
const erpReads=methodRules([
  {method:'POST',path:'*/$batch',effect:'allow',body:'odata-batch',note:'OData batch, reads only'},
  {method:'POST',path:'*/graphql',effect:'allow',body:'graphql',note:'GraphQL queries, no mutations'},
  {method:'POST',path:'/services/rest/query/v1/suiteql',effect:'allow',note:'NetSuite SuiteQL query'}
]);
// opts.method is the request method and opts.body the text of its body: empty when there is
// none, null when there is one that could not be read. A plain address is judged as a GET.
function decision(raw,policy,opts={}){
  let u; try{u=new URL(raw)}catch{return 'Invalid address'}
  const h=u.hostname.toLowerCase().replace(/\.$/,'');
  if(u.username||u.password)return 'Credentials in address';
  if(!['https:','http:','wss:','ws:'].includes(u.protocol))return 'Restricted scheme';
  if(!h)return 'Invalid host';
  if(policy.httpsOnly&&!['https:','wss:'].includes(u.protocol))return 'HTTPS required';
  if(policy.block.some(d=>matches(h,d)))return 'Blocked by site policy';
  if(policy.allow.length&&!policy.allow.some(d=>matches(h,d)))return 'Outside allowed sites';
  const socket=['ws:','wss:'].includes(u.protocol),method=socket?'WS':String(opts.method||'GET').toUpperCase();
  const rules=rulesOf(policy);
  if(!rules)return 'Invalid method rules';
  // Whatever goes wrong while reading what a page sent, the request does not pass.
  let stopped;try{stopped=blockedBy(rules,method,u,h,opts.body);}catch{stopped='Request body could not be checked';}
  if(stopped)return stopped;
  // An empty batch means the browser did not show us what is in it.
  if(!policy.readOnly&&method==='POST'&&opts.body===''&&rules.some(r=>r.effect==='block'&&onHost(r,h))&&(pathReadings(u)||[]).some(p=>/\$batch$/i.test(p)))return 'Request body could not be checked';
  if(policy.readOnly&&overrides(u).some(m=>!SAFE.includes(m)))return 'Read-only method policy';
  if(policy.readOnly&&!SAFE.includes(method)){
    let why;try{why=opened(rules,method,u,h,opts.body);}catch{why='Request body could not be checked';}
    if(why)return socket?'WebSockets unavailable in read-only mode':why;
  }
  if(policy.shields&&trackers.some(d=>matches(h,d)))return 'Tracker list';
  return '';
}
const base = Object.freeze({httpsOnly:true,shields:true,readOnly:false,downloads:true,exportFiles:true,allow:[],block:[]});
function parseList(s) {
  if(typeof s!=='string'||s.length>2600)throw Error('Site list too long.');
  return [...new Set(s.split(/[ ,\n]+/).filter(Boolean).map(hostName))];
}
// Where a copy of the activity record goes. Only hashes, times and action names are
// ever sent, and no password for the receiving system is kept here.
function activityExport(v){
  if(!v||typeof v!=='object'||Array.isArray(v))throw Error('Invalid activity export.');
  for(const k of Object.keys(v))if(!['endpoint','outbox','required','maxBacklog','maxDelaySeconds'].includes(k))throw Error('Unknown activity export field.');
  const out={outbox:v.outbox===true,required:v.required===true,maxBacklog:v.maxBacklog??1000,maxDelaySeconds:v.maxDelaySeconds??60};
  if(!Number.isSafeInteger(out.maxBacklog)||out.maxBacklog<1||out.maxBacklog>100000||!Number.isSafeInteger(out.maxDelaySeconds)||out.maxDelaySeconds<5||out.maxDelaySeconds>3600)throw Error('Invalid activity export limit.');
  if(v.endpoint!==undefined){
    let u;try{u=new URL(v.endpoint);}catch{throw Error('Invalid activity export address.');}
    if(u.protocol!=='https:'||u.username||u.password||u.search||u.hash||u.href.length>512)throw Error('Activity export needs a plain HTTPS address, with no name, password or query in it.');
    out.endpoint=u.href;
  }
  if(!out.endpoint&&!out.outbox)throw Error('Activity export needs an address or a local outbox.');
  return Object.freeze(out);
}
// Named checks. Each one pins the program that runs it, the definition of the check
// and the key that signs its answer.
function namedChecks(v){
  if(!v||typeof v!=='object'||Array.isArray(v)||Object.keys(v).length>16)throw Error('Use at most 16 named checks.');
  const out={};
  for(const [id,c] of Object.entries(v)){
    if(!/^[a-z0-9][a-z0-9-]{0,47}$/.test(id)||!c||typeof c!=='object')throw Error('Invalid check name.');
    for(const k of Object.keys(c))if(!['title','connector','manifest','resultKey'].includes(k))throw Error('Unknown field in check '+id+'.');
    for(const k of ['connector','manifest'])if(typeof c[k]!=='string'||!/^[a-f0-9]{64}$/.test(c[k]))throw Error('Check '+id+' is not pinned.');
    if(c.title!==undefined&&(typeof c.title!=='string'||!/^[\x20-\x7e]{1,60}$/.test(c.title)))throw Error('Invalid title for check '+id+'.');
    let key;try{key=crypto.createPublicKey({key:Buffer.from(String(c.resultKey),'base64'),format:'der',type:'spki'});}catch{throw Error('Check '+id+' has no readable result key.');}
    if(key.asymmetricKeyType!=='ed25519')throw Error('Check '+id+' needs an Ed25519 result key.');
    out[id]=Object.freeze({title:c.title||id,connector:c.connector,manifest:c.manifest,resultKey:c.resultKey});
  }
  return Object.freeze(out);
}
// A policy can name the controls it depends on. A browser that lacks one refuses the
// policy instead of running without that control.
const CONTROLS=['method-rules','activity-export','named-checks','policy-version'];
const keyId=key=>hash((key instanceof crypto.KeyObject?key:crypto.createPublicKey(key)).export({format:'der',type:'spki'})).slice(0,16);
function verifyGrant(blob,pub,now=Date.now()){
  if(Buffer.byteLength(blob)>32768)throw Error('Oversized grant.');
  const signed=JSON.parse(blob);
  if(typeof signed.body!=='string'||typeof signed.signature!=='string')throw Error('Unverified policy.');
  const signer=(Array.isArray(pub)?pub:[pub]).find(k=>crypto.verify(null,Buffer.from(signed.body),k,Buffer.from(signed.signature,'base64')));
  if(!signer)throw Error('Unverified policy.');
  const g=JSON.parse(signed.body);
  if(g.product!=='Quorum Browser'||g.version!==1||!Number.isSafeInteger(g.expires)||g.expires<=now||!Number.isSafeInteger(g.issued)||g.issued>now||g.issued>=g.expires)throw Error('Expired or invalid policy.');
  if(!/^[a-z0-9-]{1,64}$/.test(g.workspace)||!Array.isArray(g.allow)||!g.allow.length||!Array.isArray(g.block)||!g.httpsOnly)throw Error('Missing deployment controls.');
  // The stock exercise needs its own program. A policy with named checks can leave it out.
  if((g.connector!==undefined||!g.checks)&&(typeof g.connector!=='string'||!/^[a-f0-9]{64}$/.test(g.connector)))throw Error('Connector not pinned.');
  for (const k of ['httpsOnly','readOnly','shields','downloads','exportFiles'])if(typeof g[k]!=='boolean')throw Error('Invalid control.');
  if(g.requires!==undefined&&(!Array.isArray(g.requires)||g.requires.some(x=>!CONTROLS.includes(x))))throw Error('This policy needs a newer version of Quorum Browser.');
  if(g.policyVersion!==undefined&&(!Number.isSafeInteger(g.policyVersion)||g.policyVersion<1))throw Error('Invalid policy version.');
  const out={...g,allow:g.allow.map(hostName),block:g.block.map(hostName),policyVersion:g.policyVersion??0};
  if(g.methodRules!==undefined)out.methodRules=methodRules(g.methodRules);
  if(g.activityExport!==undefined)out.activityExport=activityExport(g.activityExport);
  if(g.checks!==undefined)out.checks=namedChecks(g.checks);
  // Facts about the signature. They are not part of the signed text.
  Object.defineProperties(out,{signer:{value:keyId(signer)},digest:{value:hash(signed.body)}});
  return Object.freeze(out);
}
function management(dir,pub){
  const file=path.join(dir,'grant.json'), stop=path.join(dir,'STOP');
  const raw=fs.readFileSync(file,'utf8');
  const policy=verifyGrant(raw,pub);
  let stopped=false,changed=false;
  return {policy, live(){
    if(stopped)return false;
    try{
      if(policy.expires<=Date.now()||fs.existsSync(stop))stopped=true;
      else if(fs.readFileSync(file,'utf8')!==raw)stopped=changed=true;
    }catch{stopped=changed=true;}
    return !stopped;
  },
  // The policy file itself changed or is being replaced. A stop file or the end date is not this.
  get changed(){return changed;},
  // True when the folder now holds a newer policy from a trusted key. The browser can
  // then restart under it. Anything else is a stop.
  renewed(){
    try{return !fs.existsSync(stop)&&verifyGrant(fs.readFileSync(file,'utf8'),pub).policyVersion>policy.policyVersion;}catch{return false;}
  }};
}
module.exports={CONTROLS,OVERRIDE,base,decision,destination,engines,erpReads,methodRules,methodsMatter,hash,keyId,historyURL,hostName,management,matches,parseList,trackers,verifyGrant};
