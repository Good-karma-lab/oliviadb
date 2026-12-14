/* SPDX-License-Identifier: Apache-2.0 */
/* Programs whose calls repeat a shape the library learns (spec/dli-programs.md 3.6,
 * "Patterns"): per customer a GU (or GN) of the customer and then GNPs of the ACCT segment
 * type, each into its own I/O area, until GE. Run in client mode only (c_abi_client.rs), with
 * pattern learning on and off: the program prints what it read as a digest, and the test
 * requires the same digest each way and counts the requests the server received.
 *
 * Every expectation comes from the data this program loads and the manuals' rules, never from
 * an earlier answer: a GU of a customer returns it ("GU call", IMS 15 Application Programming
 * APIs, SC19-3647-04); a GNP naming a segment type returns the parent's dependents of that type
 * in sequence, then GE after the last (Messages and Codes, Volume 4, GC19-4243-03, "GE"); a GN
 * returns the roots in key sequence and GB after the last ("GB").
 *
 * argv[2] = "load": only load the database. Else the mode: "gu" (a GU of each customer, then
 * its accounts), "gn" (a GN of the next customer, then its accounts: the same calls again), or
 * "shift" (the accounts are read in full for the first customers, then only the first of them
 * and a GU of the next customer, so a learned pattern stops matching). argv[3]: customers read
 * (default 60; customers 1-200 in turn, "gn" at most 200). Prints "digest=<hex> segments=<n>" and "ok"
 * when every check holds. */
#include "oliviadb_dli.h"
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static const char *DBD =
    "         DBD   NAME=DOSDB,ACCESS=(HIDAM,VSAM)\n"
    "         SEGM  NAME=CUST,PARENT=0,BYTES=16\n"
    "         FIELD NAME=(CUSTNO,SEQ,U),BYTES=6,START=1,TYPE=C\n"
    "         SEGM  NAME=ACCT,PARENT=CUST,BYTES=12\n"
    "         FIELD NAME=(ACCTNO,SEQ,U),BYTES=4,START=1,TYPE=C\n"
    "         SEGM  NAME=TXN,PARENT=ACCT,BYTES=8\n"
    "         FIELD NAME=(TNO,SEQ,U),BYTES=2,START=1,TYPE=C\n"
    "         DBDGEN\n         FINISH\n         END\n";
static const char *PSBL =
    "         PCB   TYPE=DB,DBDNAME=DOSDB,PROCOPT=L,KEYLEN=12\n"
    "         SENSEG NAME=CUST,PARENT=0\n         SENSEG NAME=ACCT,PARENT=CUST\n"
    "         SENSEG NAME=TXN,PARENT=ACCT\n"
    "         PSBGEN LANG=COBOL,PSBNAME=DOSLOAD,CMPAT=YES\n         END\n";
static const char *PSBA =
    "         PCB   TYPE=DB,DBDNAME=DOSDB,PROCOPT=A,KEYLEN=12\n"
    "         SENSEG NAME=CUST,PARENT=0\n         SENSEG NAME=ACCT,PARENT=CUST\n"
    "         SENSEG NAME=TXN,PARENT=ACCT\n"
    "         PSBGEN LANG=COBOL,PSBNAME=DOSREAD,CMPAT=YES\n         END\n";

static int fails = 0;
#define CHECK(c, msg) do { if (!(c)) { printf("FAIL: %s (%s)\n", msg, oliviadb_last_error()); fails++; } } while (0)

static const int GE = ('G' << 8) | 'E', GB = ('G' << 8) | 'B';
#define CUSTOMERS 200

/* Customer c (1-based) has accounts(c) accounts (none for every fifth customer) and no
 * transactions. */
static int accounts(int c) { return c % 5 == 0 ? 0 : 1 + (c * 7) % 9; }
static int txns(int c) { (void)c; return 0; }

static unsigned digest = 2166136261u;
static void mix(const void *p, int n) {
    const unsigned char *b = p;
    for (int i = 0; i < n; i++) digest = (digest ^ b[i]) * 16777619u;
}

int main(int argc, char **argv) {
    if (argc < 2) return 2;
    int load_only = argc > 2 && strcmp(argv[2], "load") == 0;
    const char *mode = argc > 2 ? argv[2] : "gu";
    int readers = argc > 3 ? atoi(argv[3]) : 60;
    oliviadb_system *s = oliviadb_open(argv[1], 1);
    CHECK(s != NULL, "open");
    CHECK(oliviadb_define(s, DBD, strlen(DBD)) == 0, "define DBD");
    CHECK(oliviadb_define(s, PSBL, strlen(PSBL)) == 0, "define PSBL");
    CHECK(oliviadb_define(s, PSBA, strlen(PSBA)) == 0, "define PSBA");

    char isrt[] = "ISRT", gu[] = "GU  ", gn[] = "GN  ", gnp[] = "GNP ";
    char cust[] = "CUST     ", acct[] = "ACCT     ", txn[] = "TXN      ";
    char io[16];
    oliviadb_program *p = oliviadb_schedule(s, "DOSLOAD", OLIVIADB_RUNTIME_ASCII_BE);
    CHECK(p != NULL, "schedule load");
    oliviadb_set_current(p);
    unsigned char *pcb = oliviadb_pcb_address(p, 1);
    for (int c = 1; c <= CUSTOMERS; c++) {
        memset(io, ' ', sizeof io);
        snprintf(io, sizeof io, "C%05d", c);
        memcpy(io + 6, "NAME      ", 10);
        CHECK(CBLTDLI(isrt, pcb, io, cust, NULL) == 0, "load customer");
        for (int a = 1; a <= accounts(c); a++) {
            memset(io, ' ', sizeof io);
            snprintf(io, sizeof io, "A%03d", a);
            memcpy(io + 4, "ACCOUNT ", 8);
            CHECK(CBLTDLI(isrt, pcb, io, acct, NULL) == 0, "load account");
            for (int t = 1; t <= txns(c); t++) {
                memset(io, ' ', sizeof io);
                snprintf(io, sizeof io, "%02d", t);
                memcpy(io + 2, "TXNDAT", 6);
                CHECK(CBLTDLI(isrt, pcb, io, txn, NULL) == 0, "load transaction");
            }
        }
    }
    CHECK(oliviadb_terminate(p) == 0, "end load");
    if (load_only) {
        printf("%s\n", fails ? "failed" : "ok");
        return fails ? 1 : 0;
    }

    p = oliviadb_schedule(s, "DOSREAD", OLIVIADB_RUNTIME_ASCII_BE);
    CHECK(p != NULL, "schedule read");
    oliviadb_set_current(p);
    pcb = oliviadb_pcb_address(p, 1);
    if (strcmp(mode, "gn") == 0 && readers > CUSTOMERS) readers = CUSTOMERS;
    int segments = 0, gnmode = strcmp(mode, "gn") == 0, shift = strcmp(mode, "shift") == 0;
    for (int r = 0; r < readers; r++) {
        int c = 1 + r % CUSTOMERS;
        char q[40], want[17], aio[12];
        memset(io, ' ', sizeof io);
        if (gnmode) {
            /* The customers in key sequence ("GN call"), GB after the last. */
            CHECK(CBLTDLI(gn, pcb, io, cust, NULL) == 0, "GN of the next customer");
        } else {
            snprintf(q, sizeof q, "CUST    (CUSTNO  = C%05d)", c);
            CHECK(CBLTDLI(gu, pcb, io, q, NULL) == 0, "GU of the customer");
        }
        snprintf(want, sizeof want, "C%05dNAME      ", c);
        CHECK(memcmp(io, want, 16) == 0, "the customer's data");
        mix(io, 16);
        segments++;
        int na = accounts(c);
        /* shift: after the first 20 customers read, only the first account is read. */
        int take = (shift && r >= 20 && na > 1) ? 1 : na;
        for (int a = 1; a <= take; a++) {
            memset(aio, ' ', sizeof aio);
            CHECK(CBLTDLI(gnp, pcb, aio, acct, NULL) == 0, "GNP ACCT: the account");
            snprintf(want, sizeof want, "A%03dACCOUNT ", a);
            CHECK(memcmp(aio, want, 12) == 0 && memcmp(pcb + 20, "ACCT    ", 8) == 0, "GNP ACCT: the account in sequence");
            mix(aio, 12);
            segments++;
        }
        if (take == na) {
            memset(aio, ' ', sizeof aio);
            CHECK(CBLTDLI(gnp, pcb, aio, acct, NULL) == GE, "GNP ACCT: GE after the last account");
        }
    }
    if (gnmode) {
        memset(io, ' ', sizeof io);
        /* After customer 20 (the last loaded), a GN of the next root gives GB. */
        CHECK(CBLTDLI(gn, pcb, io, cust, NULL) == (readers == CUSTOMERS ? GB : 0), "GB after the last customer");
    }
    CHECK(oliviadb_terminate(p) == 0, "end read");
    printf("digest=%08x segments=%d\n", digest, segments);
    printf("%s\n", fails ? "failed" : "ok");
    return fails ? 1 : 0;
}
