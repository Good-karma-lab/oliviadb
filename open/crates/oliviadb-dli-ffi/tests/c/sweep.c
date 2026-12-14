/* SPDX-License-Identifier: Apache-2.0 */
/* Sequential reads of different lengths through a DL/I server that runs GN calls ahead of
 * the program (spec/dli-programs.md 3.6). Run in client mode only (c_abi_client.rs), which
 * counts the server's requests and the results run ahead and not used. Every expectation
 * comes from the data loaded here and the manuals' rules: a GN on the root type returns the
 * roots in key sequence and GB after the last (Application Programming APIs, SC19-3647-04,
 * "GN/GHN call", PDF p.29; Messages and Codes, Volume 4, GC19-4243-03, "GB", PDF p.146).
 *
 * argv[2]: "load" (only load), "sweep" (every root in one walk), "short" (argv[3] walks: a GU
 * of a root and the 9 roots after it). Prints "ok" and exits 0 when every check holds. */
#include "oliviadb_dli.h"
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static const char *DBD =
    "         DBD   NAME=SWDB,ACCESS=(HIDAM,VSAM)\n"
    "         SEGM  NAME=CUST,PARENT=0,BYTES=16\n"
    "         FIELD NAME=(CUSTNO,SEQ,U),BYTES=6,START=1,TYPE=C\n"
    "         DBDGEN\n         FINISH\n         END\n";
static const char *PSB =
    "         PCB   TYPE=DB,DBDNAME=SWDB,PROCOPT=A,KEYLEN=6\n"
    "         SENSEG NAME=CUST,PARENT=0\n"
    "         PSBGEN LANG=COBOL,PSBNAME=SWPSB,CMPAT=YES\n         END\n";

static int fails = 0;
#define CHECK(c, msg) do { if (!(c)) { printf("FAIL: %s (%s)\n", msg, oliviadb_last_error()); fails++; } } while (0)
static const int GB = ('G' << 8) | 'B';
#define ROOTS 3000

int main(int argc, char **argv) {
    if (argc < 3) return 2;
    oliviadb_system *s = oliviadb_open(argv[1], 1);
    CHECK(s != NULL, "open");
    CHECK(oliviadb_define(s, DBD, strlen(DBD)) == 0, "define DBD");
    CHECK(oliviadb_define(s, PSB, strlen(PSB)) == 0, "define PSB");
    char isrt[] = "ISRT", gu[] = "GU  ", gn[] = "GN  ", cust[] = "CUST     ";
    char io[16];
    oliviadb_program *p = oliviadb_schedule(s, "SWPSB", OLIVIADB_RUNTIME_ASCII_BE);
    CHECK(p != NULL, "schedule");
    oliviadb_set_current(p);
    unsigned char *pcb = oliviadb_pcb_address(p, 1);
    /* Roots C00001.. in key sequence, in one program that ends; the reader is another. */
    for (int i = 1; i <= ROOTS; i++) {
        memset(io, ' ', sizeof io);
        snprintf(io, sizeof io, "C%05d", i);
        memcpy(io + 6, "NAME      ", 10);
        CHECK(CBLTDLI(isrt, pcb, io, cust, NULL) == 0, "load");
    }
    CHECK(oliviadb_terminate(p) == 0, "end load");
    p = oliviadb_schedule(s, "SWPSB", OLIVIADB_RUNTIME_ASCII_BE);
    CHECK(p != NULL, "schedule the reader");
    oliviadb_set_current(p);
    pcb = oliviadb_pcb_address(p, 1);
    if (strcmp(argv[2], "load") == 0) {
        /* nothing to read */
    } else if (strcmp(argv[2], "sweep") == 0) {
        for (int i = 1; i <= ROOTS; i++) {
            char want[7];
            memset(io, ' ', sizeof io);
            CHECK(CBLTDLI(gn, pcb, io, cust, NULL) == 0, "sweep: the next root");
            snprintf(want, sizeof want, "C%05d", i);
            CHECK(memcmp(io, want, 6) == 0, "sweep: in key sequence");
        }
        memset(io, ' ', sizeof io);
        CHECK(CBLTDLI(gn, pcb, io, cust, NULL) == GB, "sweep: GB after the last root");
    } else if (strcmp(argv[2], "short") == 0) {
        int walks = argc > 3 ? atoi(argv[3]) : 50;
        for (int w = 0; w < walks; w++) {
            char q[40], want[7];
            int first = 1 + w * 37 % (ROOTS - 20);
            snprintf(q, sizeof q, "CUST    (CUSTNO  = C%05d)", first);
            memset(io, ' ', sizeof io);
            CHECK(CBLTDLI(gu, pcb, io, q, NULL) == 0, "short: GU");
            for (int k = 1; k <= 9; k++) {
                memset(io, ' ', sizeof io);
                CHECK(CBLTDLI(gn, pcb, io, cust, NULL) == 0, "short: GN");
                snprintf(want, sizeof want, "C%05d", first + k);
                CHECK(memcmp(io, want, 6) == 0, "short: the root after the one before");
            }
        }
    }
    CHECK(oliviadb_terminate(p) == 0, "end");
    printf("%s\n", fails ? "failed" : "ok");
    return fails ? 1 : 0;
}
