/* SPDX-License-Identifier: Apache-2.0 */
/* A hold walk (GHN, REPL) through a DL/I server, counted in
 * round trips by the test that runs it (oliviadb-dli-lib tests/round_trips.rs reads the
 * server's frame counters around the "walk" run). Run in client mode only.
 *   argv[2] "load": insert the customers and end. argv[2] "walk": update every one of them,
 * with a sync point every 100 updates, and end; prints "ok" when each GHN returned the next customer in key sequence (Application
 * Programming APIs, SC19-3647-04, "GN/GHN call") and each REPL answered blank. */
#include "oliviadb_dli.h"
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define N 1000
#define CYCLE 100
static const char *DBD =
    "         DBD   NAME=RTDB,ACCESS=(HIDAM,VSAM)\n"
    "         SEGM  NAME=CUST,PARENT=0,BYTES=16\n"
    "         FIELD NAME=(CUSTNO,SEQ,U),BYTES=6,START=1,TYPE=C\n"
    "         FIELD NAME=CNAME,BYTES=10,START=7,TYPE=C\n"
    "         DBDGEN\n         FINISH\n         END\n";
static const char *PSB =
    "         PCB   TYPE=DB,DBDNAME=RTDB,PROCOPT=A,KEYLEN=6\n"
    "         SENSEG NAME=CUST,PARENT=0\n"
    "         PSBGEN LANG=COBOL,PSBNAME=RTPSB,CMPAT=YES\n         END\n";

static char isrt[] = "ISRT", ghn[] = "GHN ", repl[] = "REPL", gu[] = "GU  ";
static char cust[] = "CUST     ";

int main(int argc, char **argv) {
    if (argc < 3) return 2;
    int load = strcmp(argv[2], "load") == 0;
    oliviadb_system *s = oliviadb_open(argv[1], 1);
    if (!s) return 3;
    if (oliviadb_define(s, DBD, strlen(DBD)) != 0 || oliviadb_define(s, PSB, strlen(PSB)) != 0) return 4;
    oliviadb_program *p = oliviadb_schedule(s, "RTPSB", OLIVIADB_RUNTIME_ASCII_BE);
    if (!p) return 5;
    oliviadb_set_current(p);
    unsigned char *pcb = oliviadb_pcb_address(p, 1);
    char io[32];
    int bad = 0;
    for (int i = 1; i <= N; i++) {
        if (load) {
            snprintf(io, sizeof io, "C%05dN%04d     ", i, i);
            if (CBLTDLI(isrt, pcb, io, cust, NULL) != 0) bad++;
            continue;
        }
        char want[16];
        snprintf(want, sizeof want, "C%05d", i);
        memset(io, ' ', 16);
        if (CBLTDLI(ghn, pcb, io, cust, NULL) != 0 || memcmp(io, want, 6) != 0) bad++;
        memcpy(io + 6, "UPDATED   ", 10);
        if (CBLTDLI(repl, pcb, io, NULL) != 0) bad++;
        if (i % CYCLE == 0 && i < N) {
            /* A sync point every CYCLE updates, then a keyed GU of the customer just replaced,
             * as a batch program that commits in intervals does (positions reset at the sync point). */
            char q[48];
            snprintf(q, sizeof q, "CUST    (CUSTNO  = C%05d)", i);
            if (oliviadb_sync(p) != 0) bad++;
            oliviadb_set_current(p);
            if (CBLTDLI(gu, pcb, io, q, NULL) != 0 || memcmp(io, q + 19, 6) != 0) bad++;
        }
    }
    if (oliviadb_terminate(p) != 0) bad++;
    oliviadb_close(s);
    if (!bad) printf("ok\n");
    return bad ? 1 : 0;
}
