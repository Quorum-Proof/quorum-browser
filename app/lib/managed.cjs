'use strict';
// Finds the policy this computer is under. A company puts it in a folder that only an
// administrator can change. When that folder exists the browser is managed, whatever
// the command line says, and a missing or damaged policy stops it.
const fs=require('node:fs'),path=require('node:path'),crypto=require('node:crypto');
// A reason that can be shown to the person at the keyboard.
class Refusal extends Error{}

function machineFolders(platform=process.platform,env=process.env){
 if(platform==='darwin')return ['/Library/Application Support/QuorumProof/Browser'];
 if(platform!=='win32')return ['/etc/quorumproof/browser'];
 // The usual place comes first, so a changed environment variable cannot hide it.
 return [...new Set(['C:\\ProgramData',env.ProgramData].filter(Boolean).map(d=>path.win32.join(d,'QuorumProof','Browser')))];
}
// null means a personal browser.
function discover({folders=machineFolders(),personal='',flag=false,owner=0}={}){
 for(const dir of folders){
  try{fs.lstatSync(dir);return {dir,machine:true,owner};}
  catch(e){if(e.code!=='ENOENT'&&e.code!=='ENOTDIR')return {dir,machine:true,owner,unreadable:true};}
 }
 return flag?{dir:personal,machine:false}:null;
}
// On Mac and Linux, everything on the way to the policy has to belong to the
// administrator. Windows permissions are set by the installer and are not read here.
function trusted(place,...names){
 if(place.unreadable)throw new Refusal('The policy folder on this computer cannot be read. Contact your administrator.');
 if(!place.machine||process.platform==='win32')return;
 for(const f of [path.dirname(place.dir),place.dir,...names.map(n=>path.join(place.dir,n))]){
  let s;try{s=fs.lstatSync(f);}catch{throw new Refusal('This computer is managed, but its policy is missing. Contact your administrator.');}
  if(s.isSymbolicLink()||s.uid!==place.owner||s.mode&0o022)throw new Refusal('The policy folder on this computer can be changed by other users. Contact your administrator.');
 }
}
// A company's own key replaces ours on its computers, so nobody else can sign a policy
// for them, QuorumProof included. The file may hold a second key while one is replaced.
function keysFor(place,builtin){
 trusted(place,'grant.json');
 const file=path.join(place.dir,'management.pub');
 if(!place.machine||!fs.existsSync(file))return {keys:[crypto.createPublicKey(builtin)],own:false};
 trusted(place,'management.pub');
 const text=fs.readFileSync(file,'utf8'),blocks=text.match(/-----BEGIN PUBLIC KEY-----[\s\S]+?-----END PUBLIC KEY-----/g)||[];
 try{
  if(!blocks.length||blocks.length>4||text.includes('PRIVATE KEY'))throw 0;
  const keys=blocks.map(b=>crypto.createPublicKey(b));
  if(keys.some(k=>k.asymmetricKeyType!=='ed25519'))throw 0;
  return {keys,own:true};
 }catch{throw new Refusal('The policy key on this computer is not a usable Ed25519 public key. Contact your administrator.');}
}
// A version can only go up. An older policy is refused even when its signature and
// dates are good, and so are two different policies that carry the same version.
function accept(policy,file,logged){
 let kept={version:0,digest:''};
 try{
  const v=JSON.parse(fs.readFileSync(file,'utf8'));
  if(!Number.isSafeInteger(v.version)||v.version<0||!/^[a-f0-9]{64}$/.test(v.digest))throw 0;
  kept=v;
 }catch(e){if(e.code!=='ENOENT')throw new Refusal('The record of the last policy version is damaged. Contact your administrator.');}
 if(logged&&logged.version>=kept.version)kept=logged;
 if(policy.policyVersion<kept.version)throw new Refusal('This policy is older than the one this computer already used. It holds version '+policy.policyVersion+' and version '+kept.version+' was in force.');
 if(policy.policyVersion===kept.version&&kept.version>0&&policy.digest!==kept.digest)throw new Refusal('Two different policies carry version '+kept.version+'. Issue the change under a higher number.');
 const next=file+'.next',fd=fs.openSync(next,'w',0o600);
 try{fs.writeSync(fd,JSON.stringify({version:policy.policyVersion,digest:policy.digest}));fs.fsyncSync(fd);}finally{fs.closeSync(fd);}
 fs.renameSync(next,file);
}
module.exports={Refusal,accept,discover,keysFor,machineFolders,trusted};
