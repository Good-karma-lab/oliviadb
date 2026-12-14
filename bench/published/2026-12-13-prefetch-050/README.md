Docker cells of the adaptive read-ahead window and the whole record after a GU (docs/benchmarks.md,
"Adaptive read-ahead windows and the whole record after a GU"). Images `oliviadb:prefetch050` and
`oliviadb-bench:prefetch050`, servers at 4 CPUs and 384 MB each, block cache 128 MB, volumes of the 100 M-segment
bank database (BANK2) and the deep-dossier database (BANK3, 38,000 roots), cold phase (both servers restarted
and the VM's page cache dropped before every cell), RTT added with tc netem on the harness container, exclusive
window (CPU idle of the host 74 to 94 % before each cell, `cpu_idle_pct_before`).

* `cells.jsonl`: the result, 108 cells (gnp-dossier and deep-dossier; 1 and 16 programs; RTT 0, 1, 2 ms;
  variants `on` (record prefetch), `off` (`OLIVIADB_DLI_RECORD_PREFETCH=0`), `pg` (PostgreSQL); 3 interleaved
  repetitions). One JSON object per cell with the server's counter changes in `srv_delta`.
* `first-pass-short.jsonl`: a first pass of the same matrix with op counts that turned out shorter than 10 s on
  the fast cells; kept as a second set of repetitions, not used in the table. Its medians set the op counts of
  the result (`cells-prefetch.sh`).
* Generated with `bench/bank-scale/harness/cells-prefetch.sh` (WLS="gnp-dossier deep-dossier").
* `rtt0-remeasure.jsonl`: RTT 0 only, on and off, after the order experiment (the first cell after a restart pays the host's cold file
  cache): a discarded warm-up cell before each row, on and off alternating by repetition (`NO_PG=1`). These replace the RTT 0 on/off cells of `cells.jsonl`.
