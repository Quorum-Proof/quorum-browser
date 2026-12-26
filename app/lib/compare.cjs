'use strict';
function compare(left,right){
  const lines=t=>t.slice(0,150000).split(/[\r\n]+/).map(x=>x.trim().replace(/\s+/gu,' ')).filter(Boolean);
  const a=lines(left),b=lines(right);
  function extra(s,t){
    const m=new Map();for(const v of t)m.set(v,1+(m.get(v)||0));
    return s.filter(v=>{if(!m.get(v))return true;m.set(v,m.get(v)-1);return false;});
  }
  const gone=extra(a,b),added=extra(b,a);
  return {same:a.length===b.length&&a.every((x,i)=>x===b[i]),added:added.length,removed:gone.length,right:added.slice(0,30).map(x=>x.slice(0,320)),left:gone.slice(0,30).map(x=>x.slice(0,320)),limited:left.length>=150000||right.length>=150000};
}
module.exports={compare};
