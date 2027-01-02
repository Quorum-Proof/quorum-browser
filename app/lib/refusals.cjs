'use strict';
// The writes that were stopped, in a short list. Past the limit they are counted on
// one last line, so a page that sends many harmless ones cannot hide the next.
const MORE='More requests were stopped';
// Returns what belongs in the activity log, or nothing when it is already there.
function record(list,req,reason,limit){
 let host='',path='';try{const u=new URL(req.url);host=u.host;path=u.pathname.slice(0,120);}catch{}
 const same=list.find(x=>x.method===req.method&&x.host===host&&x.path===path&&x.reason===reason);
 if(same){same.count++;return '';}
 if(list.length<limit){list.push({method:req.method,host,path,reason,count:1});return reason;}
 if(list[limit]){list[limit].count++;return '';}
 list.push({method:'',host:'',path:'',reason:MORE,count:1});return MORE;
}
module.exports={MORE,record};
