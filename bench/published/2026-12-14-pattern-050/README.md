Docker cells of call-pattern learning (docs/benchmarks.md, "Call patterns: a dossier of several segment types in one request").
Images `oliviadb:pattern050` and `oliviadb-bench:pattern050` (the harness's JNI library is the client under test), servers at 4 CPUs
and 384 MB each, block cache 128 MB, the 100 M-segment bank volume (BANK2) and the deep-dossier database (BANK3, 38,000 roots).

* `cells.jsonl`: 40 cells, warm phase (the servers are not restarted between cells), 1 and 16 programs, RTT 0 and 1 ms. typed-dossier:
  variants `on` and `off` (`OLIVIADB_DLI_PATTERN=0`: the record prefetch stays on), 2 repetitions; deep-dossier: `on`, `off`, `pg`
  (PostgreSQL), 2 repetitions. A discarded warm-up cell before each row, the order of on and off alternating by repetition. One JSON object
  per cell with the server's counter changes in `srv_delta`. The aim was 3 repetitions: the window allowed 2.
* `cold-phase-pilot.jsonl`: 4 typed-dossier cells of a first attempt with a cold phase (server restarted and page cache dropped before each
  cell); stopped, not used in the table: a cold file cache bounds every variant alike (2,267 against 2,330 dossiers/s at RTT 0, one program).
* Generated with `bench/bank-scale/harness/cells-prefetch.sh` (`PHASE=warm`, `OFFENV=OLIVIADB_DLI_PATTERN=0`, `RTTS="0 1"`, `NO_PG=1` for typed-dossier).
