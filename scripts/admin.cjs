'use strict';
// For administrators and auditors. Needs Node.js and nothing else, and uses no network.
//   node scripts/admin.cjs sign policy.json policy-key.pem > grant.json
//   node scripts/admin.cjs policy grant.json management.pub
//   node scripts/admin.cjs receipt receipt.json result-key.txt
//   node scripts/admin.cjs log company-log.ndjson activity.jsonl
const fs=require('node:fs'),crypto=require('node:crypto');
const {verifyGrant,hash}=require('../app/lib/policy.cjs'),{verify}=require('../app/lib/audit.cjs'),{checkCopy}=require('../app/lib/siem.cjs'),{verifyReceipt}=require('../app/lib/tieout.cjs');
const read=f=>fs.readFileSync(f,'utf8');
// The public key as PEM text or as the single line that a policy uses for resultKey.
const single=f=>{const s=read(f).trim();return s.startsWith('-----')?crypto.createPublicKey(s).export({type:'spki',format:'der'}).toString('base64'):s;};
const jobs={
 sign(policy,key){
  const secret=crypto.createPrivateKey(read(key));
  if(secret.asymmetricKeyType!=='ed25519')throw Error('Use an Ed25519 key.');
  const body=JSON.stringify({product:'Quorum Browser',version:1,issued:Date.now()-1000,...JSON.parse(read(policy))}),grant=JSON.stringify({body,signature:crypto.sign(null,Buffer.from(body),secret).toString('base64')});
  const p=verifyGrant(grant,crypto.createPublicKey(secret));
  process.stdout.write(grant);
  console.error('Signed version '+p.policyVersion+' for '+p.workspace+' with key '+p.signer+'. Valid until '+new Date(p.expires).toISOString()+'.'+(p.policyVersion?'':' Add policyVersion, or an older copy can be put back.'));
 },
 policy(grant,pub){
  const keys=read(pub).match(/-----BEGIN PUBLIC KEY-----[\s\S]+?-----END PUBLIC KEY-----/g).map(k=>crypto.createPublicKey(k)),p=verifyGrant(read(grant),keys);
  console.log('PASS  Version '+p.policyVersion+' for '+p.workspace+', signed with key '+p.signer+', valid until '+new Date(p.expires).toISOString());
 },
 receipt(file,key){
  const r=verifyReceipt(read(file),single(key));
  console.log('PASS  The receipt is genuine and unchanged. SHA-256 '+hash(read(file)));
  console.log((r.ties?'The screens and the books agree on all '+r.values+' values.':r.broken?r.broken+' of '+r.values+' values do not tie.':'The values tie, but the check itself did not pass.')+(r.outside?' '+r.outside+' other values are outside this check.':'')+(r.complete?'':' Part of the pages could not be read.'));
  for(const x of r.rows.filter(x=>x.ties===false))console.log('  '+[x.key.replaceAll('|','-'),x.line&&'line '+x.line,x.field].filter(Boolean).join(' ')+'  left screen '+x.left+', left books '+x.books.left+', right screen '+x.right+', right books '+x.books.right);
 },
 log(copy,local){
  const text=read(local),r=checkCopy(read(copy),text);let chain='';
  try{verify(text);}catch(e){chain=e.message;}
  for(const w of [...(chain?['The local log does not hold together. '+chain]:[]),...r.wrong])console.log('FAIL  '+w);
  if(chain||r.wrong.length){process.exitCode=1;return;}
  console.log('PASS  All '+r.records+' records in the company copy match the log from this computer.');
 }
};
const [job,...files]=process.argv.slice(2);
if(!Object.hasOwn(jobs,job)||files.length!==2){console.error(read(__filename).split('\n').filter(l=>l.startsWith('//')).map(l=>l.slice(3)).join('\n'));process.exitCode=2;}
else try{jobs[job](...files);}catch(e){console.error('FAIL  '+e.message);process.exitCode=1;}
