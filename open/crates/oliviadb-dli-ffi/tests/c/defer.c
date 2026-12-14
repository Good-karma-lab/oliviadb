/* SPDX-License-Identifier: Apache-2.0 */
/* defer_repl (OLIVIADB_DLI_DEFER_REPL=1): a REPL right after a successful hold call answers
 * blank at once and goes to the server with the program's next call. Run in client mode only
 * (c_abi_client.rs), with the option on. The program's data is what it loaded; what is
 * expected of the REPL itself (blank for a REPL after a hold call, DA for one that changed
 * the key field) is the rule of the DL/I REPL call (status codes DA and DJ: the same
 * expectations as oliviadb-dli/tests/calls.rs), the deferral being this client's option:
 *   - the next hold call on the PCB answers the REPL's status when it is not blank, and does
 *     not run;
 *   - a commit point sends the REPL first, a backout drops it;
 *   - the updates are in the database after the commit point.
 * Prints "ok" and exits 0 when every check holds. */
#include "oliviadb_dli.h"
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static const char *DBD =
    "         DBD   NAME=DEDB,ACCESS=(HIDAM,VSAM)\n"
    "         SEGM  NAME=CUST,PARENT=0,BYTES=16\n"
    "         FIELD NAME=(CUSTNO,SEQ,U),BYTES=6,START=1,TYPE=C\n"
    "         FIELD NAME=CNAME,BYTES=10,START=7,TYPE=C\n"
    "         DBDGEN\n         FINISH\n         END\n";
static const char *PSB =
    "         PCB   TYPE=DB,DBDNAME=DEDB,PROCOPT=A,KEYLEN=6\n"
    "         SENSEG NAME=CUST,PARENT=0\n"
    "         PSBGEN LANG=COBOL,PSBNAME=DEPSB,CMPAT=YES\n         END\n";

static int fails = 0;
#define CHECK(c, msg) do { if (!(c)) { printf("FAIL: %s (%s)\n", msg, oliviadb_last_error()); fails++; } } while (0)

static char isrt[] = "ISRT", ghn[] = "GHN ", ghu[] = "GHU ", repl[] = "REPL", gu[] = "GU  ";
static char cust[] = "CUST     ";
static const int DA = ('D' << 8) | 'A';

static oliviadb_program *start(oliviadb_system *s) {
    oliviadb_program *p = oliviadb_schedule(s, "DEPSB", OLIVIADB_RUNTIME_ASCII_BE);
    oliviadb_set_current(p);
    return p;
}

int main(int argc, char **argv) {
    if (argc < 2) return 2;
    oliviadb_system *s = oliviadb_open(argv[1], 1);
    CHECK(s != NULL, "open");
    CHECK(oliviadb_define(s, DBD, strlen(DBD)) == 0, "define DBD");
    CHECK(oliviadb_define(s, PSB, strlen(PSB)) == 0, "define PSB");
    char io[32];
    oliviadb_program *p = start(s);
    unsigned char *pcb = oliviadb_pcb_address(p, 1);
    for (int i = 1; i <= 4; i++) {
        snprintf(io, sizeof io, "C0000%dOLD       ", i);
        CHECK(CBLTDLI(isrt, pcb, io, cust, NULL) == 0, "load");
    }
    CHECK(oliviadb_terminate(p) == 0, "end load");

    /* 1. GHN, REPL, GHN, REPL ... each REPL answers blank; the sweep is not disturbed. */
    p = start(s);
    pcb = oliviadb_pcb_address(p, 1);
    for (int i = 1; i <= 3; i++) {
        char want[7];
        snprintf(want, sizeof want, "C0000%d", i);
        memset(io, ' ', 16);
        CHECK(CBLTDLI(ghn, pcb, io, cust, NULL) == 0 && memcmp(io, want, 6) == 0 && memcmp(io + 6, "OLD", 3) == 0, "GHN after a deferred REPL gives the next root");
        memcpy(io + 6, "NEW       ", 10);
        CHECK(CBLTDLI(repl, pcb, io, NULL) == 0, "REPL answers blank");
        CHECK(memcmp(pcb + 10, "  ", 2) == 0, "the PCB's status is blank");
    }
    /* The last REPL is sent by the commit point. */
    CHECK(oliviadb_sync(p) == 0, "commit point sends the REPL");
    CHECK(oliviadb_terminate(p) == 0, "end 1");

    p = start(s);
    pcb = oliviadb_pcb_address(p, 1);
    for (int i = 1; i <= 4; i++) {
        char want[24];
        snprintf(want, sizeof want, "C0000%d%s", i, i <= 3 ? "NEW       " : "OLD       ");
        memset(io, ' ', 16);
        char q[32];
        snprintf(q, sizeof q, "CUST    (CUSTNO  = C0000%d)", i);
        int rc = CBLTDLI(gu, pcb, io, q, NULL);
        CHECK(rc == 0 && memcmp(io, want, 16) == 0, "every REPL reached the database");
    }
    CHECK(oliviadb_terminate(p) == 0, "end check 1");

    /* 2. A REPL that changed the key: blank at once, DA with the next call, which did not run. */
    p = start(s);
    pcb = oliviadb_pcb_address(p, 1);
    memset(io, ' ', 16);
    CHECK(CBLTDLI(ghu, pcb, io, "CUST    (CUSTNO  = C00002)", NULL) == 0, "GHU C00002");
    memcpy(io, "C00099", 6);
    CHECK(CBLTDLI(repl, pcb, io, NULL) == 0, "the REPL that changed the key answers blank for now");
    memset(io, ' ', 16);
    CHECK(CBLTDLI(ghn, pcb, io, cust, NULL) == DA, "the next call answers the REPL's DA");
    CHECK(io[0] == ' ', "and did not run");
    CHECK(memcmp(pcb + 10, "DA", 2) == 0, "the PCB's status is DA");
    /* The program goes on: a hold call that is its own call works again. */
    CHECK(CBLTDLI(ghu, pcb, io, "CUST    (CUSTNO  = C00003)", NULL) == 0 && memcmp(io, "C00003", 6) == 0, "the program goes on");
    CHECK(oliviadb_terminate(p) == 0, "end 2");

    /* 3. A backout drops a REPL not sent. */
    p = start(s);
    pcb = oliviadb_pcb_address(p, 1);
    CHECK(CBLTDLI(ghu, pcb, io, "CUST    (CUSTNO  = C00004)", NULL) == 0, "GHU C00004");
    memcpy(io + 6, "GONE      ", 10);
    CHECK(CBLTDLI(repl, pcb, io, NULL) == 0, "REPL");
    CHECK(oliviadb_backout(p) == 0, "backout");
    {
        int rc = CBLTDLI(gu, pcb, io, "CUST    (CUSTNO  = C00004)", NULL);
        CHECK(rc == 0 && memcmp(io + 6, "OLD       ", 10) == 0, "the backed out REPL is not in the database");
    }
    CHECK(oliviadb_terminate(p) == 0, "end 3");

    if (fails) return 1;
    printf("ok\n");
    return 0;
}
