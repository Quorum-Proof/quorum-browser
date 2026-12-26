"""Regression checks from release review. Each result must be observable on a real page."""
from pathlib import Path
import subprocess,json,sys
b=Path(sys.argv[1]).resolve()
failed=[]
def case(name,html,steps,status,reason=''):
    p=subprocess.run([b,'run','-'],input=json.dumps({'pages':{'/':html},'steps':[{'op':'open','url':'/'},*steps]}).encode(),capture_output=True,timeout=15)
    d=json.loads(p.stdout)
    ok=p.returncode==status and (d['ok']==(status==0)) and (not reason or reason.lower() in str(d.get('error')).lower())
    if name=='recent tab':ok=ok and d['steps'][-1]['tab']=='zz' and d['steps'][-1]['viewport']==[350,800]
    if not ok:failed.append(name)
    print('PASS' if ok else 'FAIL',name,p.returncode,str(d.get('error'))[:115])
def expect(sel='p',**props):return dict(op='expect',target=sel,**props)
def click():return dict(op='click',target='button')
case('hidden receipt','<p hidden>Approved</p>',[expect(text='Approved')],1)
case('invisible ancestor','<section style="opacity:0"><p>Approved</p></section>',[expect(contains='Approved')],1)
case('nested decoy','<p>Ready<span hidden>Approved</span></p>',[expect(contains='Approved')],1)
case('inner whitespace','<p>\n  Order \t  placed  \n</p>',[expect(text='Order placed')],0)
case('late failure','<button onclick="setTimeout(()=>document.body.innerHTML=\'<p>Rejected</p>\',100)">Save</button>',[click(),expect(visible=False)],1)
case('background error','<button onclick="setTimeout(()=>console.error(747),90)">Save</button>',[click()],1,'747')
case('asynchronous change in another tab','<button onclick="setTimeout(()=>console.error(748),90)">Save</button>',[click(),dict(op='open',tab='other',url='/')],1,'748')
case('missing fixture','<p>Here</p>',[dict(op='open',url='/unserved')],2,'fixture')
case('hash reload','<p>Fresh</p><button onclick="document.querySelector(\'p\').textContent=\'Edited\'">Edit</button><a href="#x">More</a>',[click(),dict(op='click',target='a'),dict(op='reload'),expect(text='Fresh')],0)
case('only check real controls','<p role="switch" aria-checked="true">On</p>',[expect(checked=False)],1)
case('sensitive field presence','<input disabled type="password">',[expect('input',disabled=True),expect('input',visible=True)],0)
case('relative URL','<p>OK</p>',[dict(op='expect',url='/')],0)
case('recent tab','<p>OK</p>',[dict(op='open',url='/',tab='zz'),dict(op='resize',width=350,height=800),dict(op='open',url='/',tab='notes'),dict(op='close'),expect(visible=True)],0)
case('expired wait','<p>OK</p>',[dict(op='wait',target='p',text='No',timeout_ms=90)],1)
case('stale final assertion','<p>Pending</p><button onclick="setTimeout(()=>document.querySelector(\'p\').textContent=\'Rejected\',100)">Save</button>',[click(),expect(text='Pending')],1)
case('late submit on close','<button onclick="setTimeout(()=>console.error(749),80)">Save</button>',[click(),dict(op='close')],1,'749')
case('wait into visible result','<button onclick="setTimeout(()=>document.querySelector(\'p\').hidden=false,100)">Save</button><p hidden>Confirmed</p>',[click(),dict(op='wait',target='p',text='Confirmed'),expect(visible=True)],0)
case('hidden child ignored','<p>Done<span style="display:none">Wrong</span></p>',[expect(text='Done')],0)
if failed:raise SystemExit('Failed: '+', '.join(failed))
