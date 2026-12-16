<!-- SPDX-License-Identifier: Apache-2.0 -->
# Stage 5: Run the programs

The programs keep their DL/I calls. What changes around them: they are compiled on the new
platform, linked with `liboliviadb_dli` instead of the IMS language interface, and started by a
small **host** that does what the region controller does on IMS (open the databases, schedule
the PSB, pass the PCB list to the program, commit at its end). The same executable then runs
in its own process or through the server, chosen by one setting.

<figure class="olv-diagram" markdown>

--8<-- "docs/assets/diagrams/dli-embed.svg"

<figcaption>A host passes each DL/I call from program storage through the C ABI to the DL/I engine, which keeps the databases in stores; in client mode the library sends the calls to oliviadb-server instead</figcaption>
</figure>

**You are done when** every program builds, runs in process and through the server on the
rehearsal data, and its job script returns the condition codes its JCL step expects.

## The languages and their entry points

| Program | Entry point | What to know |
|---|---|---|
| COBOL | `CALL 'CBLTDLI'` (or `CEETDLI`, `AIBTDLI`) | GnuCOBOL 3.x programs move unchanged: the library takes the number of arguments of each `CALL` from the COBOL run time (`cob_get_num_params`, looked up when the call is made, no link dependency on libcob), as IMS ends the list at the last address. Other COBOL runtimes (Micro Focus and Visual COBOL, ACUCOBOL-GT, and any that offers no such count) and C, Rust, Java or Python hosts need the count: a leading parmcount (the argument count as a fullword, which IMS takes as optional) in each `CALL`, or `oliviadb_set_argc` from a C host. GnuCOBOL 3.1 and later is tested on Linux and macOS |
| PL/I | `CALL PLITDLI` | always the parmcount first and the address of the PCB pointer, as on IMS. A PL/I compiler that can call a C library links it the same way |
| Assembler | `ASMTDLI` | needs a runtime that executes the assembler code and calls the library; the library does not run mainframe object code |
| C, Rust, Java, Python | `CBLTDLI` in C; the `oliviadb-dli` bindings | [the same calls from C, Rust, Java and Python](../dli-quickstart.md#the-same-calls-from-c-rust-java-and-python) |

The status code is in the PCB after every call, as on IMS. The entry points also return it (0
for blank, else the two characters), -1 for a call that could not be attributed to a program or
PCB, -2 for a call that ended the program abnormally (U0777 deadlock victim, U0778 ROLL), -3
in process for a call that needs a lock another program holds (nothing was done; the host
retries it).

## 1. The program

The rehearsal's report program reads PARTDB: every part and its stock in hierarchic sequence
(unqualified GN until GB), then one part by key (GU) and its stock (GNP until GE). After each
call it prints one line of its **call log**: the function, the status (`--` for blank), the
segment name and level the PCB reports, and the I/O area. Stage 6 compares these logs.

<!-- test: guide-mainframe/src/PARTRPT.cbl -->
```cobol
       IDENTIFICATION DIVISION.
       PROGRAM-ID. PARTRPT.
      *    Reads PARTDB: every part and its stock in hierarchic
      *    sequence, then one part by key and its stock. Each call
      *    prints one line of the call log: function, status, the
      *    segment the PCB names, its level and the I/O area.
       DATA DIVISION.
       WORKING-STORAGE SECTION.
       01  FUNC       PIC X(4).
       01  PART-Q.
           05 FILLER  PIC X(19) VALUE 'PART    (PARTNO  = '.
           05 Q-KEY   PIC X(6).
           05 FILLER  PIC X     VALUE ')'.
       01  IO-AREA    PIC X(20).
       01  SHOWN      PIC X(2).
       LINKAGE SECTION.
       01  DBPCB.
           05 DBD-NAME   PIC X(8).
           05 SEG-LEVEL  PIC X(2).
           05 STATUS-CD  PIC X(2).
           05 PROC-OPT   PIC X(4).
           05 FILLER     PIC S9(9) COMP.
           05 SEG-NAME   PIC X(8).
           05 KEY-LEN    PIC S9(9) COMP.
           05 SENS-SEGS  PIC S9(9) COMP.
           05 KEY-FB     PIC X(10).
       PROCEDURE DIVISION USING DBPCB.
      *    The whole database: unqualified GN until GB.
           MOVE 'GN  ' TO FUNC
           PERFORM UNTIL STATUS-CD = 'GB'
               MOVE SPACES TO IO-AREA
               CALL 'CBLTDLI' USING FUNC DBPCB IO-AREA
               PERFORM LOG-CALL
           END-PERFORM
      *    One part by key, then its dependents until GE.
           MOVE 'GU  ' TO FUNC
           MOVE 'P00001' TO Q-KEY
           MOVE SPACES TO IO-AREA
           CALL 'CBLTDLI' USING FUNC DBPCB IO-AREA PART-Q
           PERFORM LOG-CALL
           MOVE 'GNP ' TO FUNC
           PERFORM UNTIL STATUS-CD NOT = SPACES
               MOVE SPACES TO IO-AREA
               CALL 'CBLTDLI' USING FUNC DBPCB IO-AREA
               PERFORM LOG-CALL
           END-PERFORM
           GOBACK.
       LOG-CALL.
           MOVE STATUS-CD TO SHOWN
           IF STATUS-CD = SPACES
               MOVE '--' TO SHOWN
           END-IF
           DISPLAY FUNC ' ' SHOWN ' ' SEG-NAME ' ' SEG-LEVEL ' '
                   IO-AREA.
```

* `DBPCB`: the database PCB mask as IMS lays it out: DBD name, level, status, processing options,
  a reserved fullword, the segment name, the key feedback length, the number of sensitive
  segments and the key feedback area (`KEYLEN=10`).
* `PART-Q`: a qualified SSA, `PART    (PARTNO  = P00001)`: segment name padded to 8, field name
  padded to 8, a two-character operator, the value.

!!! agent "Ask your agent"
    ```text
    Using the oliviadb-migrate skill, prepare our COBOL programs in src/ for GnuCOBOL: list every compiler dependency GnuCOBOL reports, and add a call log
    (function, status, segment name, level, I/O area) behind a switch so the same program prints it on
    IMS and on OliviaDB. Change nothing else in the programs' logic.
    ```

## 2. The host

On IMS the region controller schedules the PSB and calls the program with its PCB list. Here
a small C program does it:

<!-- test: guide-mainframe/src/run.c -->
```c
/* The region controller's part for PARTRPT: opens the store, loads the DBDs and PSBs,
 * schedules RPTPSB and calls the program with its database PCB.
 * usage: run <store directory> <library directory> */
#include <stddef.h>
#include <libcob.h>
#include <stdio.h>
#include "oliviadb_dli.h"

extern int PARTRPT(void *pcb);

int main(int argc, char **argv) {
    if (argc < 3) return 2;
    cob_init(0, NULL);
    oliviadb_system *sys = oliviadb_open(argv[1], 1);
    if (!sys || oliviadb_load_library(sys, argv[2]) != 0) {
        fprintf(stderr, "%s\n", oliviadb_last_error());
        return 1;
    }
    oliviadb_program *prog = oliviadb_schedule(sys, "RPTPSB", OLIVIADB_RUNTIME_ASCII_BE);
    if (!prog) {
        fprintf(stderr, "%s\n", oliviadb_last_error());
        return 1;
    }
    oliviadb_set_current(prog);
    PARTRPT(oliviadb_pcb_address(prog, 1));
    int rc = oliviadb_terminate(prog);
    oliviadb_close(sys);
    return rc == 0 ? 0 : 1;
}
```

* `oliviadb_open(dir, 1)`: the store (created when missing); `1`: every commit is on disk when
  it returns. With `OLIVIADB_DLI_SERVER` set, the library connects to that server instead and
  the directory is not used.
* `oliviadb_load_library`: every `*.dbd` and `*.psb` of the library.
* `oliviadb_schedule(sys, "RPTPSB", OLIVIADB_RUNTIME_ASCII_BE)`: the PSB, with the
  representation of the program's data (stage 2).
* `oliviadb_pcb_address(prog, 1)`: the first database PCB (0 is the I/O PCB). A program with
  several PCBs gets them all, in the PSB's order.
* `oliviadb_terminate`: the program's normal end, a commit; `oliviadb_abort` backs out, as an
  abnormal end does.

A host for many programs reads the program and PSB names from its arguments, as
`PARM='DLI,PROGRAM,PSB'` names them on IMS. A host that also registers randomizing modules,
exit routines or GSAM data sets does so between `oliviadb_load_library` and
`oliviadb_schedule` ([embedding the DL/I layer](../integration.md)).

## 3. Build

<!-- test: guide-mainframe/50-build.sh -->
```sh
cobc -x -o run src/run.c src/PARTRPT.cbl -I "$OLIVIADB_HOME" -L "$OLIVIADB_HOME" -loliviadb_dli \
  -Q -Wl,-rpath,"$OLIVIADB_HOME"
```

* `cobc -x`: an executable; the C host and the COBOL program in one.
* `-I`, `-L`, `-loliviadb_dli`: the header and the library from the release directory.
* `-Q -Wl,-rpath,...`: passes the run path to the linker, so the program finds the library
  when it runs; without it set `LD_LIBRARY_PATH` (Linux) or `DYLD_LIBRARY_PATH` (macOS), the
  way `STEPLIB` names load libraries on the mainframe.

## 4. Run in process

In process the program opens the store itself. A store has one opener at a time, so the
server, which holds `plant`, stops first:

<!-- test: guide-mainframe/51-in-process.sh -->
```sh
# In process the program opens the store itself: the server must not hold it.
sh server-stop
./run plant lib | tee PARTRPT.inprocess.log
```

<!-- test: guide-mainframe/51-in-process.out -->
```text
GN   -- PART     01 P00001BOLT
GN   -- STOCK    02 NRTH000120
GN   -- STOCK    02 SOUT000040
GN   GA PART     01 P00002NUT
GN   -- STOCK    02 NRTH000300
GN   GA PART     01 P00003WASHER
GN   GB          00
GU   -- PART     01 P00001BOLT
GNP  -- STOCK    02 NRTH000120
GNP  -- STOCK    02 SOUT000040
GNP  GE PART     01
```

GA is an unqualified GN that moved up to a higher level (the next part); GB the end of the
database; GE a GNP that found no more dependents. If the server still held the store, the open
would fail with `store plant is open in process PID`.

## 5. Run through the server

The same executable, unchanged, with two settings: where the server is and the key file. On
the server's host it uses the Unix socket; from another host the native protocol over TLS:

<!-- test: guide-mainframe/52-through-server.sh -->
```sh
sh server-start
# The same executable, on this host, through the server's Unix socket ...
OLIVIADB_DLI_SERVER=unix:dli.sock OLIVIADB_DLI_KEY_FILE=batch-key ./run plant lib > PARTRPT.socket.log
# ... and as from another host: the native protocol over TLS.
OLIVIADB_DLI_SERVER=localhost:7655 OLIVIADB_DLI_CA_FILE=server.pem OLIVIADB_DLI_KEY_FILE=batch-key \
  ./run plant lib > PARTRPT.tls.log
cmp PARTRPT.inprocess.log PARTRPT.socket.log && cmp PARTRPT.inprocess.log PARTRPT.tls.log
echo "the three runs printed the same call log"
```

<!-- test: guide-mainframe/52-through-server.out -->
```text
the three runs printed the same call log
```

| Setting | Meaning |
|---|---|
| `OLIVIADB_DLI_SERVER` | `unix:/path` (the server's `dli.programs.unix`) or `host:port` (its `native_listen`, TLS); unset: in process |
| `OLIVIADB_DLI_KEY_FILE` | a file holding the job's API key (preferred); `OLIVIADB_DLI_KEY` the key itself |
| `OLIVIADB_DLI_CA_FILE` | a CA file for the server's certificate; default: the platform's roots |
| `OLIVIADB_DLI_SERVER_NAME` | the name the certificate must carry, when it is not the host of the address |
| `OLIVIADB_DLI_STORE` | the store, when the server serves several |

The principal of the key (`batch`) must have the PSB in its grants; another PSB is refused at
scheduling. A server that cannot be reached or refuses the key fails the open with the reason
in `oliviadb_last_error()`: the library never opens the store itself instead. The read-ahead
settings of the library are in stage 8; every setting is on [the DL/I start
page](../dli-quickstart.md#every-setting).

## 6. From JCL to job scripts

A DL/I batch step becomes a step of your scheduler that runs the host with the settings its
JCL gave:

| JCL | Here |
|---|---|
| `EXEC PGM=DFSRRC00,PARM='DLI,PARTRPT,RPTPSB'` | the host, which names the program and schedules the PSB |
| `STEPLIB` | the run path linked into the executable, or `LD_LIBRARY_PATH` / `DYLD_LIBRARY_PATH` |
| The database DD statements (`IMS`, the data sets of each database) | in process: the store directory the host opens (and `oliviadb_map_database` for a database in a store of its own); through the server: `OLIVIADB_DLI_SERVER` |
| GSAM, HSAM, SHSAM DD statements | `oliviadb_set_dd` in the host, with the data set's file |
| `SYSOUT`, `SYSPRINT` | the program's standard output and error, redirected to files |
| The step's condition code, `COND=`, `IF RC` | the host's exit status |
| `BKO=`, `IEFRDER` (dynamic backout, the batch log) | `oliviadb_schedule_batch(sys, psb, runtime, bko, disk_log)` with what the JCL says: with both, ROLB backs out to the last commit point and SETS and ROLS work; `oliviadb_schedule` runs as BKO=N. An abnormal end (`oliviadb_abort`, or the connection's end through the server) backs out the unit of work either way |
| A checkpoint restart (`XRST` with a checkpoint ID) | the program's XRST call: checkpoints are kept in the database |

The rehearsal's job script, a step that runs the report through the server and keeps its
SYSOUT:

<!-- test: guide-mainframe/53-job.sh -->
```sh
# //PARTRPT EXEC PGM=DFSRRC00,PARM='DLI,PARTRPT,RPTPSB', as a step of the scheduler.
export OLIVIADB_DLI_SERVER=unix:dli.sock   # where the databases are
export OLIVIADB_DLI_KEY_FILE=batch-key     # the job's identity
rc=0
./run plant lib > PARTRPT.sysout || rc=$?  # SYSOUT, and the step's condition code
echo "PARTRPT ended with code $rc, $(wc -l < PARTRPT.sysout | tr -d ' ') lines of SYSOUT"
```

<!-- test: guide-mainframe/53-job.out -->
```text
PARTRPT ended with code 0, 11 lines of SYSOUT
```

!!! agent "Ask your agent"
    ```text
    Using the oliviadb-migrate skill, write one job script per DL/I step of jcl/ as the
    runbook's Run the programs page, step 6, maps it: the host with the program and PSB of
    the step's PARM, the store or OLIVIADB_DLI_SERVER for its database DDs, the GSAM DDs as
    oliviadb_set_dd in the host, SYSOUT to files, the exit status as the condition code.
    Build each program with GnuCOBOL against liboliviadb_dli, run every job once in process
    and once through the server on the rehearsal store, and report the exit codes.
    ```

Next: [stage 6, prove parity](parity.md).
