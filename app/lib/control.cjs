'use strict';
const {spawn}=require('node:child_process');
const fs=require('node:fs');
const os=require('node:os');
const path=require('node:path');
const {hash}=require('./policy.cjs');
const {join,question}=require('./tieout.cjs');

// The local connector is supplied by the managed product. Only the pinned
// program can run, with one of twenty-three integer inputs. No browser data,
// file names, policy claims, or strings from websites go to this process.
function proof(dir,grant,count) {
  if(!grant?.live()||!Number.isInteger(count)||count<1||count>23)throw Error('A live managed policy and 1 to 23 kits are required.');
  const bin=path.join(dir,process.platform==='win32'?'quorum-check.exe':'quorum-check');
  const stat=fs.lstatSync(bin);
  if(!stat.isFile()||stat.size>20000000||hash(fs.readFileSync(bin))!==grant.policy.connector)throw Error('Runtime integration does not match the policy.');
  return new Promise((resolve,reject)=>{
    const {app}=require('electron');
    const child=spawn(bin,[String(count)],{shell:false,windowsHide:true,stdio:['ignore','pipe','ignore'],cwd:dir,env:{HOME:app.getPath('home'),PATH:'/usr/bin:/bin:/usr/sbin:/sbin',LANG:'en_US.UTF-8'}});
    const timer=setTimeout(()=>child.kill(),55000);
    let body='';
    child.stdout.on('data',buf=>{body+=buf.toString();if(body.length>10000)child.kill();});
    child.once('error',()=>{clearTimeout(timer);reject(Error('Runtime unavailable.'));});
    child.once('close',exit=>{
      clearTimeout(timer);
      try {
        const d=JSON.parse(body);
        if(exit!==0||d.version!==1||d.verified!==true||d.quantity!==count||d.expected!==24-count||d.observed!==23-count||
           !/^j-[a-z0-9-]{6,64}$/.test(d.job)||!/^[a-f0-9]{64}$/.test(d.hash)||!grant.live())throw Error();
        resolve({job:d.job,hash:d.hash,quantity:count,expected:d.expected,observed:d.observed});
      }catch{reject(Error('Runtime did not return a verified result. No automatic retry.'));}
    });
  });
}
// A named check from the signed policy. The policy pins the program, the definition of
// the check and the key that signs the answer. The program gets the typed values and
// nothing else: no page text, address, title or file name.
function namedCheck(dir,grant,id,{values,context}) {
  const pin=grant?.live()&&grant.policy.checks&&Object.hasOwn(grant.policy.checks,id)?grant.policy.checks[id]:null;
  if(!pin)throw Error('This check is not in the policy.');
  const bin=path.join(dir,'check-'+id+(process.platform==='win32'?'.exe':''));
  let stat;try{stat=fs.lstatSync(bin);}catch{throw Error('The program for this check is not installed.');}
  if(!stat.isFile()||stat.size>20000000||hash(fs.readFileSync(bin))!==pin.connector)throw Error('The program for this check does not match the policy.');
  const q=question({check:id,manifest:pin.manifest,values,context});
  return {claims:q.claims,left:q.left,run:()=>new Promise((resolve,reject)=>{
    const child=spawn(bin,['answer'],{shell:false,windowsHide:true,stdio:['pipe','pipe','ignore'],cwd:dir,env:{HOME:os.homedir(),PATH:'/usr/bin:/bin:/usr/sbin:/sbin',LANG:'en_US.UTF-8'}});
    const timer=setTimeout(()=>child.kill('SIGKILL'),120000),parts=[];let size=0;
    child.stdout.on('data',b=>{size+=b.length;if(size>4000000)child.kill('SIGKILL');else parts.push(b);});
    child.stdin.on('error',()=>{});child.stdin.end(q.text+'\n');
    child.once('error',()=>{clearTimeout(timer);reject(Error('The program for this check could not start.'));});
    child.once('close',exit=>{
      clearTimeout(timer);
      try{
        if(exit!==0||!grant.live())throw Error('The check gave no verified result.');
        let signed;try{signed=JSON.parse(Buffer.concat(parts).toString('utf8'));}catch{throw Error('The check gave no verified result. The answer is not in the expected form.');}
        resolve(join(q.text,signed,pin.resultKey));
      }catch(e){reject(e);}
    });
  })};
}
async function confirmCheck(win,title,job){
 const {dialog}=require('electron');
 const ans=await dialog.showMessageBox(win,{type:'question',buttons:['Cancel','Run check'],defaultId:0,cancelId:0,message:'Run '+title+'?',detail:job.claims+' values from these two pages go to the check program on this computer: document, account, customer, vendor and item numbers, amounts, quantities and dates.'+(job.left?' '+job.left+' other values stay out.':'')+' No page text, addresses or files are sent.'});
 return ans.response===1;
}
async function confirmProof(win,n){
 const {dialog}=require('electron');
 const ans=await dialog.showMessageBox(win,{type:'question',buttons:['Cancel','Run check'],defaultId:0,cancelId:0,message:'Run this exercise in QuorumProof Runtime?',detail:'The managed worker receives only the sample quantity ('+n+'). The job runs offline. No open pages or files are sent.'});
 return ans.response===1;
}
module.exports={proof,confirmProof,namedCheck,confirmCheck};
