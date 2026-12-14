import json,sys
b=sys.argv[1]
ops={}
for l in open(b+'.jsonl'):
    d=json.loads(l); ops[d['workload']]=(d.get('ops_per_s') or d.get('items_per_s'), d.get('p50_ms'), d.get('server_cpu_us_per_op'))
for l in open(b+'.stats.jsonl'):
    d=json.loads(l)
    w=d['gc_waits'];s=d['gc_syncs'] or 1
    print('%-9s'%d['workload'], 'ops/s %s p50 %s cpu %s |'%tuple(ops.get(d['workload'],(0,0,0))), 'w/sync %.1f'%(w/s),'sync_ms %.2f'%(d['gc_sync_ns']/s/1e6),'wait_ms %.2f'%(d['gc_wait_ns']/max(w,1)/1e6),'handle_us %.0f'%(d['gc_handle_ns']/s/1e3),'lead_us %.0f'%(d.get('gc_lead_wait_ns',0)/s/1e3),'queue_us %.1f'%(d['wal_append_ns']/max(d['wal_commits'],1)/1e3),'write_us/sync %.0f'%(d.get('wal_write_ns',0)/s/1e3))
