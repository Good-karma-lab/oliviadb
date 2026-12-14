Host measurements of dli-perf-10 (a 14-CPU Apple-silicon host, load average 5 to 25, the server run
directly, TLS on, 10 M segment bank database copied from the Docker volume, block cache 128 MB,
16 GU programs of bench/bank-scale/harness, `ps` user and system CPU of the server process per op).
Cold phase: a freshly started server, one pass. Medians of the three runs listed.

| server | runs (us of CPU per GU: user + system = total) | GU/s |
| --- | --- | --- |
| before: every table read through block_in_place (round 9 server) | 21.9+86.5=108.4, 19.7+63=82.7 | 82,846, 83,042 |
| after: 16+ workers, reads in place up to 3/4 of them | 13.9+16.2=30.0, 14.6+15.3=29.9, 13.2+14.6=27.8 | 131,908, 123,284, 145,367 |

Single-op sample of the "before" server (macOS `sample`, 5 s, warm): the threads' non-idle top frames were
kevent 184, recvfrom 119, writev 112, pread 80, pthread cond signal 141 and mutex drop 75 (the
block_in_place hand-offs), memcmp 74; blocking-pool mutex waits 713.
"After": kevent 401, recvfrom 269, writev 216, pread 165, memcmp 145, mach_msg 94, clock reads 58,
memmove 51, cond signal 50, allocator about 100, block search and cache about 110, lock table about 20.

Bulk load, 40,000 segments in batches of 256 (`dli_bulk_sync_every_throughput`, cargo test --ignored):
own store, every batch synced 0.83 MB/s (628 log syncs); system store, sync every 1 / 4 / 16 / 64 batches:
3.73 / 10.12 / 18.24 / 21.73 MB/s (159 / 42 / 12 / 5 syncs).
