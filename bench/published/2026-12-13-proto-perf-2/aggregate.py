import json,glob,statistics as st,sys
from collections import defaultdict
R='res/'
out=[]
def P(*a): out.append(' '.join(str(x) for x in a))
d=defaultdict(list)
for f in sorted(glob.glob(R+'pg-r*.jsonl')):
    for l in open(f):
        v=json.loads(l)
        if v.get('sweep') or 'throughput' not in v or v.get('rate') is not None: continue
        d[(v['workload'],v['target'])].append(v)
pg={}
for k,vs in sorted(d.items()):
    tp=[v['throughput'] for v in vs]; cpu=[v['cpu_pct_avg']*1e4/v['throughput'] for v in vs if v.get('cpu_pct_avg')]
    pg[k]=(st.median(tp),st.median(cpu) if cpu else None,len(vs),[round(x) for x in tp],st.median([v['p99_ms'] for v in vs]),sum(v['errors'] for v in vs))
    P('PG',k,len(vs),round(pg[k][0]),pg[k][3],'cpu/op',pg[k][1] and round(pg[k][1]),'p99',round(pg[k][4],2),'err',pg[k][5])
pr={}
for ver in ('before','after'):
    d=defaultdict(list)
    for f in sorted(glob.glob(R+f'proto-{ver}-r*.jsonl')):
        for l in open(f):
            v=json.loads(l)
            if 'throughput' in v: d[(v['group'],v['workload'])].append(v)
    for k,vs in d.items():
        pr[(ver,)+k]=(st.median([v['throughput'] for v in vs]),st.median([v['server_cpu_us_per_op'] for v in vs]),len(vs),st.median([v['p99_ms'] for v in vs]),sum(v['errors'] for v in vs),[round(v['throughput']) for v in vs])
keys=[k[1:] for k in pr if k[0]=='after']
P('PROTO group workload | before ops/s cpu | after ops/s cpu | n errs')
for k in keys:
    b=pr.get(('before',)+k); a=pr[('after',)+k]
    P(k, b and (round(b[0]),round(b[1],1)), (round(a[0]),round(a[1],1)), a[2], a[4], 'spread after',a[5])
open('medians.txt','w').write('\n'.join(out))
print('\n'.join(out))
json.dump({'pg':{'|'.join(k):v for k,v in pg.items()},'proto':{'|'.join(k):v for k,v in pr.items()}},open('medians.json','w'))
