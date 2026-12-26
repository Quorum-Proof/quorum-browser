"""Assemble portable example recipes from one canonical HTML fixture."""
from pathlib import Path
import json,copy,sys
here=Path(__file__).resolve().parent
dest=Path(sys.argv[1])
dest.mkdir(exist_ok=True)
def save(name,plan):
    (dest/(name+'.json')).write_text(json.dumps(plan,indent=2,ensure_ascii=False)+'\n')
a=json.loads((here/'dispatch.json').read_text())
a['pages']={'/dispatch':(here/'dispatch.html').read_text()}
save('reservation',a)
save('dispatch',a)
bad=copy.deepcopy(a)
bad['pages']['/dispatch']=a['pages']['/dispatch'].replace('loss=0;','loss=1;',1)
save('planted-error',bad)
batch=copy.deepcopy(a)
for s in batch['steps']:
    if s['op']=='fill':s['value']='{{quantity}}'
    if s['op']=='select':s.update(value='{{dock}}',label='Select {{dock}} dock')
    if s['op']=='expect' and s.get('target')=='#reserved':s['text']='{{quantity}}'
    if s['op']=='expect' and s.get('target')=='#dock':s['text']='{{dock}}'
    if s['op']=='expect' and s['target']=='#balance' and s['text']!='24':s['text']='{{expected}}'
save('orders',batch)
(dest/'orders.csv').write_text('quantity,dock,expected\n1,West,23\n11,North,13\n23,East,1\n')
keyboard=copy.deepcopy(a)
keyboard.update(name='Keyboard reservation',steps=[
 a['steps'][0],dict(op='press',key='Tab'),dict(op='expect',target='#unit',focused=True),
 dict(op='press',key='Control+a'),dict(op='press',key='7'),dict(op='expect',target='#unit',value='7'),
 dict(op='press',key='Tab'),dict(op='expect',target='#bay',focused=True),dict(op='press',key='ArrowDown'),
 dict(op='press',key='Tab'),dict(op='expect',target='#review',focused=True),dict(op='press',key='Space'),
 dict(op='expect',target='#review',checked=True),dict(op='press',key='Tab'),dict(op='expect',target='#reserve',focused=True),
 dict(op='press',key='Enter'),a['steps'][6],a['steps'][8],dict(op='expect',target='#balance',text='17')])
save('keyboard',keyboard)
save('mobile',dict(name='Phone and desktop',pages=a['pages'],steps=[a['steps'][0],dict(op='resize',width=390,height=844),dict(op='expect',target='h1',visible=True),dict(op='expect',target='.code',visible=False),dict(op='screenshot'),*a['steps'][1:],dict(op='resize',width=1280,height=720),dict(op='expect',target='.code',visible=True),dict(op='screenshot')]))
save('tabs',dict(name='Two tabs and history',pages={'/a':'<title>Queue</title><a href="/b">Open manifest</a>','/b':'<title>Manifest</title><p>Six crates</p>','/c':'<title>Notes</title>'},steps=[
 dict(op='open',url='/a',tab='source'),dict(op='click',target='a'),dict(op='expect',title='Manifest'),
 dict(op='open',url='/c',tab='notes'),dict(op='expect',title='Notes'),dict(op='switch',tab='source'),
 dict(op='expect',target='p',text='Six crates'),dict(op='back'),dict(op='expect',title='Queue'),
 dict(op='forward'),dict(op='reload'),dict(op='expect',title='Manifest'),dict(op='close'),dict(op='expect',title='Notes')]))
save('table',dict(name='Pick list',pages={'/':'<body><h1>Pick list</h1><table><tr><th>Dock</th><th>Kit</th></tr><tr><td>East</td><td>Red</td></tr><tr><td>West</td><td>Blue</td></tr></table><a href="/guide">Handbook</a>'},steps=[
 dict(op='open',url='/'),dict(op='expect',target='td',count=4),dict(op='extract',target='td:first-child'),dict(op='extract',target='a',attribute='href'),*[dict(op='read',format=kind) for kind in ('tables','links','text','markdown','html','snapshot')]]))
save('controls',dict(name='Edit and inspect',pages={'/':'<input aria-label="Item" value="Old"><input type="checkbox" id="ready" checked><button>Check</button><p style="margin-top:950px" data-dock="West">Done</p>'},steps=[
 dict(op='open',url='/'),dict(op='focus',target='input:first-child'),dict(op='clear',target='input:first-child'),
 dict(op='type',target='input:first-child',value='Kit'),dict(op='expect',target='input:first-child',value='Kit'),
 dict(op='uncheck',target='#ready'),dict(op='expect',target='#ready',checked=False),dict(op='hover',target='button'),
 dict(op='scroll',x=0,y=150),dict(op='scroll_into_view',target='p'),dict(op='expect',target='p',attribute='data-dock',equals='West'),
 dict(op='expect',target='p',contains='one'),dict(op='settle'),dict(op='screenshot')]))
