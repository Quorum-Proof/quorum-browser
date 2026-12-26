"""Round-trip every stdio tool and require an unaided clean shutdown.
All interactions take place on embedded synthetic data pages."""
import argparse, base64, json, re, selectors, struct, subprocess, time
from pathlib import Path
from urllib.parse import quote

FORM="""<!doctype html><title>Travel kit</title><body>
<style>body{font:18px sans-serif}input,select,button{margin:8px;padding:7px}
#end{margin-top:980px}</style>
<label for="who">Box</label><input id="who" value="prefilled">
<select aria-label="Route" id="route"><option>Air</option><option>Rail</option></select>
<label><input type="checkbox" id="test">Test</label>
<button id="commit">Review</button><output id="status">Ready</output>
<a id="next" href="#end">Inspect</a><div id="end">End</div>
<script>
const b=document.querySelector('#commit'), by=id=>document.querySelector('#'+id);
b.addEventListener('mouseover',()=>b.setAttribute('data-seen','yes'));
b.addEventListener('click',()=>{
  const state=[by('who').value,by('route').value,by('test').checked,b.getAttribute('data-seen')].join('/');
  by('status').textContent=confirm('Check fixture?')?state:'Dismissed';
  setTimeout(()=>{let x=document.createElement('p');x.id='created';x.textContent='Complete';document.body.appendChild(x)},100)
});
</script>"""
def uri(doc):return 'data:text/html;charset=utf-8,'+quote(doc)
def must(value,info):
    if not value:raise AssertionError(str(info)[:380])

class Driver:
    def __init__(self,b):
        self.p=subprocess.Popen([str(b),'mcp'],stdin=subprocess.PIPE,stdout=subprocess.PIPE)
        self.sel=selectors.DefaultSelector()
        self.sel.register(self.p.stdout,selectors.EVENT_READ)
        self.i=0
        self.used=set()
    def rpc(self,method,**params):
        self.i+=1
        packet=dict(jsonrpc='2.0',method=method,params=params)
        if not method.startswith('notifications/'):packet['id']=self.i
        self.p.stdin.write((json.dumps(packet)+'\n').encode());self.p.stdin.flush()
        if 'id' not in packet:return
        must(self.sel.select(15),('Timeout',method,params.get('name')))
        reply=json.loads(self.p.stdout.readline())
        must(reply.get('id')==self.i and 'result' in reply,reply)
        return reply['result']
    def call(self,name,fail=False,**args):
        data=self.rpc('tools/call',name=name,arguments=args)
        must(bool(data.get('isError'))==fail,(name,fail,str(data)[:300]))
        if not fail:self.used.add(name)
        c=data['content'][0]
        return c['text'] if c['type']=='text' else base64.b64decode(c['data'],validate=True)
    def open(self,doc=FORM,**extra):
        msg=self.call('open',url=uri(doc),wait='settled',**extra)
        match=re.search(r'tab: (t\d+)',msg)
        must(match and 'script_errors' not in msg,'Opening page failed')
        return match[1]
    def finish(self):
        self.p.stdin.close()
        try: must(self.p.wait(5)==0,'Server exited with an error')
        finally:
            if self.p.poll() is None:
                self.p.terminate();self.p.wait(3)
            self.sel.close()
    def introduce(self):
        hello=self.rpc('initialize',protocolVersion='2025-11-25',capabilities={},clientInfo={'name':'anvil-check','version':'1'})
        must(hello['serverInfo']['name']=='anvil-mcp',hello)
        self.rpc('notifications/initialized')
        return {t['name'] for t in self.rpc('tools/list')['tools']}

def exercise(m):
    listed=m.introduce()
    t=m.open()
    def use(name,**args):return m.call(name,tab=t,**args)
    def body_only():
        return '\n'.join(line for line in use('read',format='text').splitlines() if 'data:text' not in line)
    must(t+':' in m.call('tabs'),'missing tab')
    use('resize',width=900,height=560)
    snap=use('read',format='snapshot')
    ref=re.search(r'button "Review".*?\[ref=(n\d+)\]',snap)
    must(ref,'Review button missing from snapshot')
    found=use('find',selector='#commit')
    must(ref[1]+' (' in found,found)
    use('click',target='#missing',fail=True)
    use('wait_for',selector='#created',timeout_ms=70,fail=True)
    use('focus',target='#who')
    use('fill',target='#who',value='Case')
    use('press',key='End')
    use('type',text='-7')
    use('select',target='#route',value='Rail')
    use('check',target='#test',checked=True)
    use('check',target='#test',checked=True)
    use('hover',target=ref[1])
    use('dialog',message='Check fixture?',accept=True)
    use('click',target=ref[1])
    use('wait_for',selector='#created',settled=True,timeout_ms=2000)
    text=body_only()
    must('Case-7/Rail/true/yes' in text,text[-300:])
    use('click',target=ref[1])
    must('Dismissed' in body_only(),'one-shot dialog leaked')
    must('DISMISSED_OK' in use('evaluate',script="document.getElementById('status').textContent==='Dismissed'?'DISMISSED_OK':'WRONG'"),'dialog state wrong')
    use('dialog',message='Not this prompt',accept=True)
    must('Unexpected dialog' in use('click',target=ref[1],fail=True),'mismatched dialog hidden')
    use('scroll',target='#end')
    use('scroll',target='#end')
    must('STILL_DOWN' in use('evaluate',script="scrollY>0?'STILL_DOWN':'NO'"),'second scroll reversed the first')
    use('scroll',x=0,y=0)
    png=use('screenshot')
    must(png[:8]==b'\x89PNG\r\n\x1a\n' and struct.unpack('>II',png[16:24])==(900,560),'Screenshot size')
    use('click',target='#next')
    must('HISTORY_TWO' in use('evaluate',script="history.length===2?'HISTORY_TWO':'N'"),'fragment history not mirrored')
    use('history',action='back')
    must('NO_HASH' in use('evaluate',script="location.hash||'NO_HASH'"),'Back failed')
    use('history',action='forward')
    must('END_HASH' in use('evaluate',script="location.hash==='#end'?'END_HASH':'N'"),'Forward failed')
    use('scroll',x=0,y=250)
    must('SCROLLED' in use('evaluate',script="scrollY>0?'SCROLLED':'NO'"),'scroll failed')
    must('[]' in use('downloads'),'unexpected download')
    if not __debug__:raise RuntimeError('Do not optimize away checks')
    other=m.open()
    m.call('click',tab=other,target=ref[1],fail=True)
    m.call('close',tab=other)
    m.open(tab=t)
    must('Stale' in use('click',target=ref[1],fail=True),'stale ref accepted')
    must('Ready' in body_only(),'action on replaced document')
    must('UNTOUCHED' in use('evaluate',script="document.getElementById('status').textContent==='Ready'?'UNTOUCHED':'WRONG'"),'action on replacement')
    use('close')
    must('No open tabs' in m.call('tabs'),'tab leaked')
    must(listed==m.used and len(listed)==21,listed-m.used)
    print('PASS all',len(listed),'tools, real asynchronous insertion, dialog only once, missing, stale and wrong-tab targets, viewport, history')

def soak(m,n):
    rss={}
    for i in range(1,n+1):
        t=m.open('<button onclick="document.body.textContent=123">Go</button>')
        m.call('click',tab=t,target='button')
        must('123' in '\n'.join(a for a in m.call('read',tab=t,format='text').splitlines() if 'data:text' not in a),'missing update')
        m.call('close',tab=t)
        if i%25==0:
            status=Path('/proc')/str(m.p.pid)/'status'
            rss[i]=int(re.search(r'VmRSS:\s+(\d+)',status.read_text())[1])
            print('cycles',i,'RSS KiB',rss[i],flush=True)
    if n>=200:must(rss[200]<=rss[50]*1.10,('RSS increased over 10%',rss))
    must('No open tabs' in m.call('tabs'),'orphan tab')

if __name__=='__main__':
    p=argparse.ArgumentParser()
    p.add_argument('binary',type=Path)
    p.add_argument('--cycles',type=int,default=0)
    p.add_argument('--timeout-check',action='store_true')
    args=p.parse_args()
    m=Driver(args.binary.resolve())
    try:
        exercise(m)
        if args.timeout_check:
            tab=m.open('<p>Disposable timer test</p>')
            start=time.monotonic()
            m.call('evaluate',tab=tab,script='while (true) {}',fail=True)
            elapsed=time.monotonic()-start
            must(elapsed<10,'evaluation did not time out within ten seconds')
            m.call('close',tab=tab)
            tab=m.open('<p>Next task</p>')
            must('AFTER_LIMIT' in m.call('evaluate',tab=tab,script="document.querySelector('p').textContent==='Next task'?'AFTER_LIMIT':'WRONG'"),'next task blocked')
            m.call('close',tab=tab)
            print('PASS evaluation limit and new task in %.2f seconds'%elapsed)
        if args.cycles:soak(m,args.cycles)
    finally:m.finish()
    print('PASS clean shutdown')
