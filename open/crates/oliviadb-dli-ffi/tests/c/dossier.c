/* SPDX-License-Identifier: Apache-2.0 */
/* A program that reads database records (customer, its accounts, their transactions) the way
 * a dossier is read: GU of a customer, then unqualified GNPs until GE. Run in client mode only
 * (c_abi_client.rs), with the server's read-ahead and record prefetch on and off: the program
 * prints what it read as a digest, and the test requires the same digest each way and counts
 * the requests the server received (round trips).
 *
 * Every expectation comes from the data this program loads and the manuals' rules, never from
 * an earlier answer: the dependents of a customer come in hierarchic sequence, each account
 * followed by its transactions ("GNP call", IMS 15 Application Programming APIs, SC19-3647-04,
 * PDF p.31, hierarchic sequence: p.27), GE after the last dependent of the parent
 * (Messages and Codes, Volume 4, "GE", PDF p.146); an account that follows the transactions
 * of the account before is a higher level than the last segment retrieved: GA (same book, "GA").
 *
 * argv[2] = "load": only load the database. argv[3]: customers read (default 20).
 * Prints "digest=<hex> segments=<n>" and "ok" when every check holds. */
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

static const int GE = ('G' << 8) | 'E', GA = ('G' << 8) | 'A';
#define CUSTOMERS 20

/* Customer c (1-based) has accounts(c) accounts of txns(c) transactions each: records of
 * 1 + a + a * t segments, from 2 to well over the 64 results a GU's answer once carried. */
static int accounts(int c) { return c % 5 == 0 ? 0 : 1 + (c * 7) % 9; }
static int txns(int c) { return (c * 3) % 13; }

static unsigned digest = 2166136261u;
static void mix(const void *p, int n) {
    const unsigned char *b = p;
    for (int i = 0; i < n; i++) digest = (digest ^ b[i]) * 16777619u;
}

int main(int argc, char **argv) {
    if (argc < 2) return 2;
    int load_only = argc > 2 && strcmp(argv[2], "load") == 0;
    int readers = argc > 3 ? atoi(argv[3]) : CUSTOMERS;
    oliviadb_system *s = oliviadb_open(argv[1], 1);
    CHECK(s != NULL, "open");
    CHECK(oliviadb_define(s, DBD, strlen(DBD)) == 0, "define DBD");
    CHECK(oliviadb_define(s, PSBL, strlen(PSBL)) == 0, "define PSBL");
    CHECK(oliviadb_define(s, PSBA, strlen(PSBA)) == 0, "define PSBA");

    char isrt[] = "ISRT", gu[] = "GU  ", gnp[] = "GNP ";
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
    int segments = 0;
    for (int r = 0; r < readers; r++) {
        int c = 1 + r % CUSTOMERS;
        char q[40], want[17];
        snprintf(q, sizeof q, "CUST    (CUSTNO  = C%05d)", c);
        memset(io, ' ', sizeof io);
        CHECK(CBLTDLI(gu, pcb, io, q, NULL) == 0, "GU of the customer");
        snprintf(want, sizeof want, "C%05dNAME      ", c);
        CHECK(memcmp(io, want, 16) == 0, "the customer's data");
        CHECK(memcmp(pcb + 20, "CUST    ", 8) == 0, "the segment name feedback after the GU");
        mix(io, 16);
        segments++;
        for (int a = 1; a <= accounts(c); a++) {
            memset(io, ' ', sizeof io);
            /* GA when the segment is at a higher level than the one before (the last
             * transaction of the account before): Messages and Codes, Volume 4, "GA". */
            int want_rc = a > 1 && txns(c) > 0 ? GA : 0;
            CHECK(CBLTDLI(gnp, pcb, io, NULL) == want_rc, "GNP: the account");
            snprintf(want, sizeof want, "A%03dACCOUNT ", a);
            CHECK(memcmp(io, want, 12) == 0 && memcmp(pcb + 20, "ACCT    ", 8) == 0, "GNP: the account in sequence");
            mix(io, 12);
            segments++;
            for (int t = 1; t <= txns(c); t++) {
                memset(io, ' ', sizeof io);
                CHECK(CBLTDLI(gnp, pcb, io, NULL) == 0, "GNP: the transaction");
                snprintf(want, sizeof want, "%02dTXNDAT", t);
                CHECK(memcmp(io, want, 8) == 0 && memcmp(pcb + 20, "TXN     ", 8) == 0, "GNP: the transaction after its account");
                mix(io, 8);
                segments++;
            }
        }
        memset(io, ' ', sizeof io);
        CHECK(CBLTDLI(gnp, pcb, io, NULL) == GE, "GNP: GE after the last dependent");
    }
    CHECK(oliviadb_terminate(p) == 0, "end read");
    printf("digest=%08x segments=%d\n", digest, segments);
    printf("%s\n", fails ? "failed" : "ok");
    return fails ? 1 : 0;
}
