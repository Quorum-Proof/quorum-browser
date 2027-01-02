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
  if(!patterns.has(rule))patterns.set(rule,new RegExp('^'+rule.path.replace(/[.+?^${}()|[\]\\]/g,'\\$&').replace(/\*/g,'[\\s\\S]*')+'$',rule.effect==='block'?'i':''));
  return patterns.get(rule);
}
const tidyPath=p=>{
  const out=[];
  for(const part of p.replace(/\\/g,'/').split('/')){const s=part.split(';')[0];if(s==='..')out.pop();else if(s&&s!=='.')out.push(s);}
  return '/'+out.join('/');
};
// Every way a server could read this path. Null when it cannot be read at all.
function pathReadings(u){
  const out=new Set();let p=u.pathname;
  for(let i=0;i<4;i++){
    out.add(tidyPath(p));
    let next;try{next=decodeURIComponent(p);}catch{return i?[...out]:null;}
    if(next===p)return [...out];
    p=next;
  }
  return null;
}
// The one plain spelling that an allow rule may match.
function plainPath(u){
  try{
    const parts=u.pathname.split('/').map(decodeURIComponent);
    return parts.slice(1,-1).includes('')||parts.some(s=>/[/\\;%\x00-\x1f]/.test(s)||s==='.'||s==='..')?null:parts.join('/');
  }catch{return null;}
}
function hasQuery(rule,u,every){
  return !rule.query||Object.entries(rule.query).every(([k,v])=>{
    const got=[...u.searchParams].filter(([n])=>n.toLowerCase()===k.toLowerCase()).map(([,x])=>x.toLowerCase());
    return got.length>0&&got[every?'every':'some'](x=>v==='*'||x===v.toLowerCase());
  });
}
const onHost=(rule,h)=>!rule.host||matches(h,rule.host);
// Two equal names in one object can be read either way, so that text is refused.
function strictJSON(text){
  const v=JSON.parse(text);
  const written=[...text.matchAll(/"(?:[^"\\]|\\.)*"\s*(:)?/g)].filter(m=>m[1]).length;
  const count=x=>x&&typeof x==='object'?Object.values(x).reduce((n,y)=>n+count(y),Array.isArray(x)?0:Object.keys(x).length):0;
  if(count(v)!==written)throw Error('Repeated name.');
  return v;
}
// The requests inside an OData batch, or null unless every part is a plain read.
// The real boundary is in a header we do not see, so a part may hold nothing after
// its own headers. Anything there could be another request to the server.
function batchReads(body,u){
  const text=body.replace(/\r\n/g,'\n').trimStart(),reads=[];
  if(/[\x00-\x08\x0b-\x1f]/.test(text))return null;
  const add=(method,target,headers)=>{
    if(!/^(?:GET|HEAD)$/.test(method)||headers.some(h=>OVERRIDE.test(h)))return false;
    try{
      const x=new URL(target,u);
      if([...x.searchParams.keys()].some(k=>OVERRIDE.test(k)))return false;
      reads.push([method,x]);return true;
    }catch{return false;}
  };
  if(text.startsWith('{')){
    let list;try{list=strictJSON(text).requests;}catch{return null;}
    return Array.isArray(list)&&list.length&&list.every(r=>r&&typeof r.url==='string'&&add(String(r.method).toUpperCase(),r.url,Object.keys(r.headers||{})))?reads:null;
  }
  const mark=/^(--[^\n]{1,200}?)[ \t]*\n/.exec(text)?.[1];
  if(!mark)return null;
  const parts=('\n'+text).split('\n'+mark).slice(1),end=parts.pop();
  if(!parts.length||!/^--\s*$/.test(end))return null;
  // A line that starts with two dashes could be the real boundary, so no header may.
  const headers=lines=>lines.every(l=>/^[A-Za-z][\w-]*:/.test(l));
  for(const part of parts){
    if(!/^[ \t]*\n/.test(part))return null;
    const [head,request='']=part.replace(/^[ \t]*\n/,'').split(/\n\n([\s\S]*)/);
    if(!headers(head.split('\n')))return null;
    const [top,after='']=request.split(/\n\n([\s\S]*)/),[first,...rest]=top.trimEnd().split('\n'),m=/^([A-Z]+) (\S+)(?: HTTP\/1\.[01])?\s*$/.exec(first);
    if(!/^content-type:[ \t]*application\/http[ \t]*(?:;|$)/im.test(head)||after.trim()||!headers(rest)||!m||!add(m[1],m[2],rest.map(l=>l.split(':')[0].trim())))return null;
  }
  return reads;
}
function graphqlReads(body){
  let v;try{v=strictJSON(body);}catch{return false;}
  const list=Array.isArray(v)?v:[v];
  return list.length>0&&list.every(o=>{
    if(typeof o?.query!=='string')return false;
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
function blockedBy(rules,method,u,h){
  const list=rules.filter(r=>r.effect==='block'&&onHost(r,h)&&(r.method==='*'||r.method===method));
  if(!list.length)return '';
  const paths=pathReadings(u);
  if(!paths)return 'Unreadable request path';
  return list.some(r=>paths.some(p=>pattern(r).test(p))&&hasQuery(r,u,false))?'Blocked by method rule':'';
}
// Whether the policy judges a request by its method, so that a header may not change it.
const methodsMatter=policy=>policy.readOnly||(rulesOf(policy)||[{effect:'block'}]).some(r=>r.effect==='block');
// Empty when an allow rule opens this request.
function opened(rules,method,u,h,body){
  const p=plainPath(u);
  if(p===null||[...u.searchParams.keys()].some(k=>OVERRIDE.test(k)))return 'Read-only method policy';
  const list=rules.filter(r=>r.effect==='allow'&&r.method===method&&onHost(r,h)&&pattern(r).test(p)&&hasQuery(r,u,true));
  if(!list.length)return 'Read-only method policy';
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
// opts.method is the request method and opts.body the text of its body. A plain
// address is judged as a GET.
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
  const stopped=blockedBy(rules,method,u,h);
  if(stopped)return stopped;
  if(policy.readOnly&&!SAFE.includes(method)){
    const why=opened(rules,method,u,h,opts.body);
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
function verifyGrant(blob,pub,now=Date.now()){
  if(Buffer.byteLength(blob)>32768)throw Error('Oversized grant.');
  const signed=JSON.parse(blob);
  if(typeof signed.body!=='string'||typeof signed.signature!=='string'||!crypto.verify(null,Buffer.from(signed.body),pub,Buffer.from(signed.signature,'base64')))throw Error('Unverified policy.');
  const g=JSON.parse(signed.body);
  if(g.product!=='Quorum Browser'||g.version!==1||!Number.isSafeInteger(g.expires)||g.expires<=now||!Number.isSafeInteger(g.issued)||g.issued>now||g.issued>=g.expires)throw Error('Expired or invalid policy.');
  if(!/^[a-z0-9-]{1,64}$/.test(g.workspace)||!Array.isArray(g.allow)||!g.allow.length||!Array.isArray(g.block)||!g.httpsOnly)throw Error('Missing deployment controls.');
  if(typeof g.connector!=='string'||!/^[a-f0-9]{64}$/.test(g.connector))throw Error('Connector not pinned.');
  for (const k of ['httpsOnly','readOnly','shields','downloads','exportFiles'])if(typeof g[k]!=='boolean')throw Error('Invalid control.');
  const out={...g,allow:g.allow.map(hostName),block:g.block.map(hostName)};
  if(g.methodRules!==undefined)out.methodRules=methodRules(g.methodRules);
  return Object.freeze(out);
}
function management(dir,pub){
  const file=path.join(dir,'grant.json'), stop=path.join(dir,'STOP');
  const raw=fs.readFileSync(file,'utf8');
  const policy=verifyGrant(raw,pub);
  let stopped=false;
  return {policy, live(){
    if(stopped)return false;
    try{
      if(policy.expires<=Date.now()||fs.existsSync(stop)||fs.readFileSync(file,'utf8')!==raw)stopped=true;
    }catch{stopped=true;}
    return !stopped;
  }};
}
module.exports={OVERRIDE,base,decision,destination,engines,erpReads,methodRules,methodsMatter,hash,historyURL,hostName,management,matches,parseList,trackers,verifyGrant};
