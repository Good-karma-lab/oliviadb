Iteration runs, not the quiet-window measurement: the host was loaded (load average 4 to 90, other CPU
above the limit; every .load.jsonl line says NOT QUIET), 1 program, the workloads gnp-dossier, gn-sweep,
online-mix, batch-update. `base-*`: image of core dli-perf-2 and its client library; `new-*`: dli-perf-3;
`pg-*`: the adapter over PostgreSQL 16 (one run each). `rttN`: N ms of netem delay on each server's
replies (bench/latency.sh). Two runs of each OliviaDB row. Operations per second; ratio = OliviaDB / adapter.
