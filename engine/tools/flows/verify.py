"""Integration tests for the release interface, using only isolated synthetic pages."""
import base64, json, os, subprocess, sys, struct
from pathlib import Path

EXE = Path(sys.argv[1]).resolve()
ROOT = Path(__file__).parent
count = 0

def run(plan, status=0, *args):
    global count
    cmd = [EXE, "run", *args, "-"]
    r = subprocess.run(cmd,input=json.dumps(plan).encode(),capture_output=True,timeout=25)
    assert r.returncode == status, (cmd, r.returncode, r.stderr[-350:],r.stdout[-600:])
    data = json.loads(r.stdout)
    assert data['ok'] is (status==0), data.get("error")
    if status != 2:
        assert data["sandbox"] == "offline" and data["schema"] == "anvil.run/1"
        assert len(data['steps']) <= len(plan['steps'])
    count += 1
    return data

def plan(*steps,html="<h1>Panel</h1>"):
    return dict(name="Check", pages={"/":html},steps=[{"op":"open","url":"/"}, *steps])

if __name__=="__main__":
    normal = plan({"op":"expect","target":"h1","text":"Panel"})
    d=run(normal,0,"--frames")
    assert d['checks']==1 and len(d['steps'])==2 and len(d['frames'])==1
    f=base64.b64decode(d['frames'][0],validate=True)
    assert f[:8]==b'\x89PNG\r\n\x1a\n'
    d=run(plan({"op":"expect","target":"h1","text":"Different"},{"op":"click","target":"#later"}),1)
    assert len(d["steps"])==2 and d['steps'][-1]['actual']=='Panel' and 'Different' in d['steps'][-1]['expected']
    run(plan({'op':'clik','target':'button'}),2)
    run(plan({'op':'expect','target':'h1','test':'Panel'}),2)
    run(plan({'op':'expect','target':'h1','text':'Panel','count':1}),2)
    run(plan({'op':'expect','target':'h1'}),2)
    run(plan({'op':'resize','width':48000,'height':10}),2)
    run(dict(steps=[]),2)
    run(plan(*[{'op':'settle'}]*129),2)
    run(plan({'op':'open','url':'https://outside.invalid/'}),2)
    run(plan({'op':'wait','target':'#missing','timeout_ms':70}),1)
    run(plan({'op':'click','target':'button'},html='<button>A</button><button>B</button>'),1)
    run(plan({'op':'click','target':'button'},html='<button disabled>Disabled</button>'),1)
    run(plan({'op':'click','target':'button'},html='<button style="display:none">Gone</button>'),1)
    run(plan({'op':'click','target':'button'},html='<button>Edge</button><div style="position:fixed;background:black;top:0;left:0;width:400px;height:400px;z-index:99"></div>'),1)
    run(plan({'op':'fill','target':'input','value':'123'},html='<input maxlength=2>'),1)
    run(plan({'op':'fill','target':'input','value':'test'},html='<input type=password>'),1)
    run(plan({'op':'close'}),0)
    run(plan({'op':'switch','tab':'missing'}),1)
    run(plan({'op':'click','target':'button'},html='<button onclick="throw new Error(1)">Bad</button>'),1)
    run(plan({'op':'settle'},html='<script src="https://outside.invalid/absent.js"></script>'),1)
    for css in ['visibility:hidden','opacity:0','display:none']:
        run(plan({'op':'expect','target':'button','visible':False},html=f'<div style="{css}"><button>Hidden</button></div>'))
        run(plan({'op':'click','target':'button'},html=f'<div style="{css}"><button>Hidden</button></div>'),1)
    transient='<button onclick="this.textContent=1;setTimeout(()=>this.textContent=0,80)">0</button>'
    run(plan({'op':'click','target':'button'},{'op':'wait','target':'button','text':'1','stable_ms':130,'timeout_ms':300},html=transient),1)
    # The live selection must paint exactly like the same visible label selected in markup.
    options='<select id="bay"><option value="w">West</option><option value="e">East</option></select>'
    selected=run(plan({'op':'select','target':'#bay','value':'e'}, {'op':'expect','target':'#bay','value':'e'},html=options),0,'--frames')
    default=run(plan(html=options.replace('value="e"','selected value="e"')),0,'--frames')
    assert len(selected['frames'])==2 and selected['frames'][-1]==default['frames'][0], "selection did not paint"
    print('PASS',count,'engine cases including real errors and a planted difference')
