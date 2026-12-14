/* SPDX-License-Identifier: Apache-2.0 */
/* GHN calls and REPLs of a hold walk through a DL/I server that runs the GHNs ahead of the
 * program and carries the read-ahead on across each REPL (spec/dli-programs.md 3.6, "A
 * read-ahead across a REPL"). Run in client mode only (c_abi_client.rs). Every expectation comes from the data
 * loaded here and the manuals' rules, never from an earlier answer:
 *   - a GHN qualified on the root type returns the roots in key sequence, GB after the last
 *     (Application Programming APIs, SC19-3647-04, "GN/GHN call", PDF p.29; Messages and
 *     Codes, Volume 4, GC19-4243-03, "GB", PDF p.146);
 *   - a program sees its own updates, also through another PCB, at once;
 *   - program isolation: a record another program updated is read only after that
 *     program's commit point, with the committed data (IMS 15 Database Administration,
 *     SC27-6784-00, chapter 15, "Locking to provide program isolation", PDF p.191);
 *   - a program holds a lock only on the record it is on: "If no updates are performed, the
 *     lock is released when the application moves to another database record"
 *     (Application Programming, IMS 15.1, "Preventing a program from updating data:
 *     processing options"), so another program updates a record the reader's calls have
 *     not reached without waiting for the reader (this program is one thread: a wait would
 *     never end).
 * Prints "ok" and exits 0 when every check holds. */
#include "oliviadb_dli.h"
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static const char *DBD =
    "         DBD   NAME=RADB,ACCESS=(HIDAM,VSAM)\n"
    "         SEGM  NAME=CUST,PARENT=0,BYTES=16\n"
    "         FIELD NAME=(CUSTNO,SEQ,U),BYTES=6,START=1,TYPE=C\n"
    "         FIELD NAME=CNAME,BYTES=10,START=7,TYPE=C\n"
    "         DBDGEN\n         FINISH\n         END\n";
static const char *PSB =
    "         PCB   TYPE=DB,DBDNAME=RADB,PROCOPT=A,KEYLEN=6\n"
    "         SENSEG NAME=CUST,PARENT=0\n"
    "         PCB   TYPE=DB,DBDNAME=RADB,PROCOPT=A,KEYLEN=6\n"
    "         SENSEG NAME=CUST,PARENT=0\n"
    "         PSBGEN LANG=COBOL,PSBNAME=RAPSB,CMPAT=YES\n         END\n";

static int fails = 0;
#define CHECK(c, msg) do { if (!(c)) { printf("FAIL: %s (%s)\n", msg, oliviadb_last_error()); fails++; } } while (0)

static char isrt[] = "ISRT", ghn[] = "GHN ", ghu[] = "GHU ", repl[] = "REPL", gu[] = "GU  ", gn[] = "GN  ";
static char cust[] = "CUST     ";
static const int GB = ('G' << 8) | 'B';
static oliviadb_program *cur;

static int next_hold(unsigned char *pcb, char *io) {
    oliviadb_set_current(cur);
    memset(io, ' ', 16);
    return CBLTDLI(ghn, pcb, io, cust, NULL);
}

int main(int argc, char **argv) {
    if (argc < 2) return 2;
    oliviadb_system *s = oliviadb_open(argv[1], 1);
    CHECK(s != NULL, "open");
    CHECK(oliviadb_define(s, DBD, strlen(DBD)) == 0, "define DBD");
    CHECK(oliviadb_define(s, PSB, strlen(PSB)) == 0, "define PSB");

    /* Forty customers C00001..C00040, named N01..N40. */
    oliviadb_program *p = oliviadb_schedule(s, "RAPSB", OLIVIADB_RUNTIME_ASCII_BE);
    CHECK(p != NULL, "schedule load");
    oliviadb_set_current(p);
    unsigned char *pcb = oliviadb_pcb_address(p, 1);
    char io[32];
    for (int i = 1; i <= 40; i++) {
        snprintf(io, sizeof io, "C%05dN%02d       ", i, i);
        CHECK(CBLTDLI(isrt, pcb, io, cust, NULL) == 0, "load customer");
    }
    CHECK(oliviadb_terminate(p) == 0, "end load");

    /* 1. A walk that replaces every third customer: each GHN returns the next customer in key
     * sequence (the replaced ones as the program changed them, not yet committed), each REPL
     * answers blank. */
    p = oliviadb_schedule(s, "RAPSB", OLIVIADB_RUNTIME_ASCII_BE);
    cur = p;
    pcb = oliviadb_pcb_address(p, 1);
    for (int i = 1; i <= 40; i++) {
        char want[16];
        snprintf(want, sizeof want, "C%05d", i);
        CHECK(next_hold(pcb, io) == 0 && memcmp(io, want, 6) == 0, "walk: the next customer");
        if (i % 3 == 0) {
            memcpy(io + 6, "REPLACED  ", 10);
            oliviadb_set_current(p);
            CHECK(CBLTDLI(repl, pcb, io, NULL) == 0, "walk: REPL answers blank");
        }
    }
    CHECK(next_hold(pcb, io) == GB, "walk: GB after the last customer");
    CHECK(oliviadb_terminate(p) == 0, "end walk");

    /* 2. Committed by the end: every third customer has the new name, the rest the old. */
    p = oliviadb_schedule(s, "RAPSB", OLIVIADB_RUNTIME_ASCII_BE);
    cur = p;
    pcb = oliviadb_pcb_address(p, 1);
    for (int i = 1; i <= 40; i++) {
        char want[32];
        if (i % 3 == 0) snprintf(want, sizeof want, "C%05dREPLACED  ", i); else snprintf(want, sizeof want, "C%05dN%02d       ", i, i);
        oliviadb_set_current(p);
        memset(io, ' ', 16);
        CHECK(CBLTDLI(gn, pcb, io, cust, NULL) == 0 && memcmp(io, want, 16) == 0, "after: the data as replaced");
    }
    CHECK(oliviadb_terminate(p) == 0, "end check");

    /* 3. A REPL right after the first GHN, another call (a GU) in the middle of the walk and the
     * walk resumed: the GHN after the GU is the next customer after the one the GU found
     * (position follows the program's own calls, the results read ahead are not used). */
    p = oliviadb_schedule(s, "RAPSB", OLIVIADB_RUNTIME_ASCII_BE);
    cur = p;
    pcb = oliviadb_pcb_address(p, 1);
    CHECK(next_hold(pcb, io) == 0 && memcmp(io, "C00001", 6) == 0, "gu: C00001");
    memcpy(io + 6, "FIRST     ", 10);
    CHECK(CBLTDLI(repl, pcb, io, NULL) == 0, "gu: REPL");
    CHECK(next_hold(pcb, io) == 0 && memcmp(io, "C00002", 6) == 0, "gu: C00002");
    CHECK(next_hold(pcb, io) == 0 && memcmp(io, "C00003", 6) == 0, "gu: C00003");
    {
        char q[] = "CUST    (CUSTNO  = C00020)";
        oliviadb_set_current(p);
        CHECK(CBLTDLI(gu, pcb, io, q, NULL) == 0 && memcmp(io, "C00020", 6) == 0, "gu: C00020");
    }
    CHECK(next_hold(pcb, io) == 0 && memcmp(io, "C00021", 6) == 0, "gu: the GHN after the GU is C00021");
    memcpy(io + 6, "AFTERGU   ", 10);
    CHECK(CBLTDLI(repl, pcb, io, NULL) == 0, "gu: REPL of C00021");
    CHECK(next_hold(pcb, io) == 0 && memcmp(io, "C00022", 6) == 0, "gu: C00022");
    CHECK(oliviadb_terminate(p) == 0, "end gu");

    /* 4. A second program updates a customer the first one's walk has not reached, while the
     * walk is under way and the first program makes no call: it is not made to wait, and the
     * first program reads the committed data when its walk gets there. */
    oliviadb_system *s2 = oliviadb_open(argv[1], 1);
    CHECK(s2 != NULL, "open a second connection");
    p = oliviadb_schedule(s, "RAPSB", OLIVIADB_RUNTIME_ASCII_BE);
    cur = p;
    pcb = oliviadb_pcb_address(p, 1);
    for (int i = 1; i <= 5; i++) {
        char want[16];
        snprintf(want, sizeof want, "C%05d", i);
        CHECK(next_hold(pcb, io) == 0 && memcmp(io, want, 6) == 0, "other: walk");
        CHECK(CBLTDLI(repl, pcb, io, NULL) == 0, "other: REPL");
    }
    oliviadb_program *w = oliviadb_schedule(s2, "RAPSB", OLIVIADB_RUNTIME_ASCII_BE);
    CHECK(w != NULL, "schedule writer");
    {
        unsigned char *wp = oliviadb_pcb_address(w, 1);
        char q[] = "CUST    (CUSTNO  = C00030)", wio[32];
        oliviadb_set_current(w);
        CHECK(CBLTDLI(ghu, wp, wio, q, NULL) == 0, "writer: GHU");
        memcpy(wio + 6, "WRITER    ", 10);
        CHECK(CBLTDLI(repl, wp, wio, NULL) == 0, "writer: REPL");
    }
    CHECK(oliviadb_terminate(w) == 0, "end writer");
    for (int i = 6; i <= 30; i++) {
        char want[16];
        snprintf(want, sizeof want, "C%05d", i);
        CHECK(next_hold(pcb, io) == 0 && memcmp(io, want, 6) == 0, "other: walk on");
        if (i == 30) CHECK(memcmp(io + 6, "WRITER    ", 10) == 0, "other: C00030 as the writer committed it");
    }
    CHECK(oliviadb_terminate(p) == 0, "end reader");
    oliviadb_close(s2);
    oliviadb_close(s);
    if (fails == 0) printf("ok\n");
    return fails ? 1 : 0;
}
