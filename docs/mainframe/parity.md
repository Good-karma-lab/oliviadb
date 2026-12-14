<!-- SPDX-License-Identifier: Apache-2.0 -->
# Stage 6: Prove parity

A program has moved when it does on OliviaDB what it did on IMS: the same calls get the same
status codes, the same segments in the I/O area and the same PCB feedback, and the databases
end up with the same contents. The proof is a comparison with what the program did **on IMS**:
OliviaDB agreeing with itself (in process against the server, one run against another) proves
nothing about IMS.

<figure class="olv-diagram" markdown>

--8<-- "docs/assets/diagrams/mainframe-parity.svg"

<figcaption>The same program runs on IMS and on OliviaDB with the same input; each writes a call log and its databases are unloaded afterwards; the logs and the data are compared, first difference first</figcaption>
</figure>

**You are done when**, for every program: its call log on OliviaDB equals its call log on IMS
line for line, its other outputs (reports, files, condition codes) are equal, and for programs
that update, the databases after the run are equal segment for segment.

## The tools

The repository has no tool that replays a trace recorded on IMS against OliviaDB. The
comparison is built from what both systems give you:

| Tool | Gives | Where |
|---|---|---|
| The program's call log | every call's function, status, segment name, level and I/O area, in order | a `DISPLAY` after each call, behind a switch, in the program (stage 5) |
| An unload before and after the run | the databases' contents | your unload program on IMS (stage 4, step 1); `oliviadb bulk export` on OliviaDB |
| `diff`, `sort`, `cmp` | the first difference | any Unix system |
| The DL/I call statistics | calls per PSB, PCB and function, with the status codes they ended with | `oliviadb stats --server ADDR` for `oliviadb serve`; `GET /v1/admin/stats` (section `dli_server`) for `oliviadb-server` |
| `OLIVIADB_DLI_TRACE=1` on the server | DL/I program frames logged | [observability](../observability.md#find-slow-or-hot-work); not a dump of PCB masks, SSAs or I/O areas |

## 1. Record the reference on IMS

For each program, with the call log switched on:

1. Unload every database the program's PSB names (the "before" unload), while nothing updates
   them.
2. Run the program with a fixed input (the same input files, the same parameters, the same
   date if it reads one).
3. Keep its SYSOUT (the call log and the reports), its output files and its condition code.
4. If it updates, unload the databases again (the "after" unload).

Transfer everything in binary (stage 4, step 2), the logs too, so nothing is converted on the
way; convert the logs' text with the same rules as the data if the programs run with ASCII.

## 2. Run the same on OliviaDB

1. Load the "before" unloads into empty stores (stage 4).
2. Run the program with the same input, in process or through the server, as production will
   run it.
3. Keep its outputs, and unload the databases afterwards with `oliviadb bulk export`.

## 3. Compare

Compare the call logs with `diff`, the reports and files with `diff` or `cmp`, the condition
codes, and the "after" unloads with the sorted comparison of stage 4, step 5. Take the
**first** difference first: later ones usually follow from it.

The rehearsal has no IMS, so the in-process run of stage 5 stands in for the reference. To
show what a difference looks like, it then runs the program on a copy of PARTDB that lost one
database record, as a transfer that dropped a record would leave it:

<!-- test: guide-mainframe/60-parity.sh -->
```sh
# The reference: the call log of the run you trust. In this rehearsal it is the in-process
# run of step 5; in a migration it is the program's SYSOUT from IMS.
cp PARTRPT.inprocess.log reference.log
# A copy of PARTDB that lost one database record (the second line after the header, part
# P00002 and its stock), as a transfer that dropped a record would leave it.
oliviadb extract --store plant --lib lib --dbd PARTDB --online --out PARTDB.extract 2> /dev/null
awk 'NR != 3' PARTDB.extract > PARTDB.damaged
oliviadb load --store damaged --lib lib --in PARTDB.damaged --ascii > /dev/null 2>&1
./run damaged lib > PARTRPT.damaged.log
# The first difference is the first thing to explain.
diff reference.log PARTRPT.damaged.log || true
```

<!-- test: guide-mainframe/60-parity.out -->
```text
4,5d3
< GN   GA PART     01 P00002NUT
< GN   -- STOCK    02 NRTH000300
```

* `oliviadb extract --online`: PARTDB as OliviaDB's text extract (one line per database record,
  after a header line), read from a copy beside the running server.
* `awk 'NR != 3'`: drops the second database record. `oliviadb load` loads the rest into a new
  store, `damaged`, offline.
* `diff`: `4,5d3` says lines 4 and 5 of the reference are missing after line 3 of the new log:
  the GN that reached part P00002 (GA: a new root) and its stock. The program read P00003 next,
  so its line follows.

## 4. Read a mismatch

| What differs | Usual cause | Where to look |
|---|---|---|
| Lines missing or extra in a GN walk | a segment missing or extra in the data | the counts and the content comparison of stage 4, step 5, for that database |
| The order of roots in an unqualified GN of an HDAM database, same set of roots | the randomizing module: `OLVHASH1` under `*`, or a rewritten routine that computes other blocks | stage 3, step 2: register the installation's routine, and test it against the IMS routine's results for the same keys |
| GE (not found) where IMS found the segment, on a qualified call | the key's bytes differ: the data's representation is not the one the program runs with (EBCDIC data, an ASCII program, or the reverse), or a conversion DBD typed the key wrongly | stage 2, step 4 (`runtime`), stage 4, step 3 |
| The same status, different bytes in the I/O area | a field converted wrongly: a signed zoned field, a binary field's byte order, bytes outside the conversion DBD's fields | stage 4, step 3 |
| A blank status where IMS gave GA or GK | a SENSEG or PROCOPT difference between the PSBs the two runs used | compare the PSB members, and on `oliviadb serve --schema` the profile |
| AC, AM | the program is not sensitive to that segment or may not make that call: a PSB differs, or a profile narrowed it | stage 2, step 5; [troubleshooting](troubleshooting.md) |
| AO, AD, AJ where IMS succeeded, or an error at scheduling | something OliviaDB refuses, named in `oliviadb_last_error()` | stage 1, step 4; [troubleshooting](troubleshooting.md) |
| A status code IMS gave that OliviaDB never produces | a part of IMS that is not here (the transaction manager, for example) | [status code coverage](../dli-coverage.md#every-status-code) |
| Different results in process and through the server, with the same data | not expected: the same engine answers both | report it as a defect, with the program, the calls and the data |

When the cause is OliviaDB and not the data or the setup, report it with the call, its SSAs,
the PCB before and after, and the two lines of the logs.

!!! agent "Ask your agent"
    ```text
    Using the oliviadb-migrate skill, prove parity for the programs in src/: for each one,
    take its IMS reference run in ims/reference/PROGRAM/ (before unload, input, SYSOUT with
    the call log, after unload), load the before unload into a fresh store, run the program
    through our server with the same input, export the databases afterwards, and compare
    call logs, reports and the after unloads (sorted). Give me one line per program: equal,
    or the first difference with its cause from the runbook's Prove parity table. Never
    use an OliviaDB run as the reference.
    ```

Next: [stage 7, cut over](cutover.md).
