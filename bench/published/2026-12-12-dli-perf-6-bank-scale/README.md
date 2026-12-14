Sizes of the bank-scale data set (bench/bank-scale) at 2k, 20k and 117k customers (10.0 M
segments of seven types, four levels deep). Not timings of a quiet machine: the host's load
average was 90 to 100 during every row (other jobs), so the load times are upper bounds. The
OliviaDB rows are `oliviadb load` (the offline loader, one process, `--ascii`), the PostgreSQL
rows COPY of seven tables (bench/bank-scale/load_pg.sh) with the foreign keys added afterwards;
sizes are the store directory (`du -sk`) and the sum of `pg_total_relation_size` of the tables
(heap, indexes, TOAST).
