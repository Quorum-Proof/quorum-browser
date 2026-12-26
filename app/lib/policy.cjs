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
function decision(raw,policy,opts={}){
  let u; try{u=new URL(raw)}catch{return 'Invalid address'}
  const h=u.hostname.toLowerCase().replace(/\.$/,'');
  if(u.username||u.password)return 'Credentials in address';
  if(!['https:','http:','wss:','ws:'].includes(u.protocol))return 'Restricted scheme';
  if(!h)return 'Invalid host';
  if(policy.httpsOnly&&!['https:','wss:'].includes(u.protocol))return 'HTTPS required';
  if(policy.block.some(d=>matches(h,d)))return 'Blocked by site policy';
  if(policy.allow.length&&!policy.allow.some(d=>matches(h,d)))return 'Outside allowed sites';
  if(policy.readOnly&&!['GET','HEAD','OPTIONS'].includes(opts.method||'GET'))return 'Read-only method policy';
  if(policy.readOnly&&['ws:','wss:'].includes(u.protocol))return 'WebSockets unavailable in read-only mode';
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
  return Object.freeze({...g,allow:g.allow.map(hostName),block:g.block.map(hostName)});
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
module.exports={base,decision,destination,engines,hash,historyURL,hostName,management,matches,parseList,trackers,verifyGrant};
