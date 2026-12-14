/* SPDX-License-Identifier: Apache-2.0
 * Upgrade test: DL/I segments written through the old release's server and read back through
 * the new one (tools/upgrade-test/upgrade.sh). Talks to a server in C ABI 14 client mode
 * (OLIVIADB_DLI_SERVER), as docs/dli-quickstart.md describes, on the quickstart's PARTDB and
 * PARTPSB. The expected status codes are the DL/I ones the quickstart page gives (blank:
 * success, GE: not found, GB: end of database, II: segment exists).
 *
 *   dli_upgrade write    three parts, each with stock segments
 *   dli_upgrade verify   every segment reads back by key and in hierarchic order, a replace
 *                        of the old release is still there, and a new insert works
 *   usage: dli_upgrade MODE LIBRARY-DIRECTORY */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include "oliviadb_dli.h"

static unsigned char *pcb;
static int failed;

static void expect(const char *what, const char *want) {
    char got[3] = {0};
    memcpy(got, pcb + 10, 2);
    int ok = memcmp(got, want, 2) == 0;
    printf("%s dli-upgrade: %s status '%s'\n", ok ? "ok  " : "FAIL", what, got);
    if (!ok) failed = 1;
}

/* A call returned a segment: blank, or GA / GK (a segment came back, with a move up a level or
 * to another type at the same level; IMS Messages and Codes, DL/I status codes). */
static int returned(void) {
    return memcmp(pcb + 10, "  ", 2) == 0 || memcmp(pcb + 10, "GA", 2) == 0 || memcmp(pcb + 10, "GK", 2) == 0;
}

static void insert_part(const char *key, const char *desc) {
    char io[21];
    snprintf(io, sizeof io, "%-6s%-14s", key, desc);
    oliviadb_set_argc(4);
    CBLTDLI("ISRT", pcb, io, "PART     ");
    expect(key, "  ");
}

static void insert_stock(const char *part, const char *loc, const char *qty) {
    char io[11], q[40];
    snprintf(q, sizeof q, "PART    (PARTNO  = %s)", part);
    snprintf(io, sizeof io, "%-4s%-6s", loc, qty);
    oliviadb_set_argc(5);
    CBLTDLI("ISRT", pcb, io, q, "STOCK    ");
    expect(loc, "  ");
}

static void read_part(const char *key, const char *desc) {
    char io[21] = {0}, q[40];
    snprintf(q, sizeof q, "PART    (PARTNO  = %s)", key);
    memset(io, ' ', 20);
    oliviadb_set_argc(4);
    CBLTDLI("GU  ", pcb, io, q);
    expect(key, "  ");
    if (memcmp(io, key, 6) != 0 || memcmp(io + 6, desc, strlen(desc)) != 0) {
        printf("FAIL dli-upgrade: GU %s read '%.20s', want '%s'\n", key, io, desc);
        failed = 1;
    }
}

int main(int argc, char **argv) {
    if (argc < 3) return 2;
    setvbuf(stdout, NULL, _IONBF, 0);
    int write = strcmp(argv[1], "write") == 0;
    oliviadb_system *sys = oliviadb_open("unused", 1);
    if (!sys || oliviadb_load_library(sys, argv[2]) != 0) {
        fprintf(stderr, "open: %s\n", oliviadb_last_error());
        return 1;
    }
    printf("ok   dli-upgrade: abi %d, remote %d\n", oliviadb_abi_version(), oliviadb_is_remote(sys));
    oliviadb_program *prog = oliviadb_schedule(sys, "PARTPSB", OLIVIADB_RUNTIME_ASCII_LE);
    if (!prog) {
        fprintf(stderr, "schedule: %s\n", oliviadb_last_error());
        return 1;
    }
    oliviadb_set_current(prog);
    pcb = oliviadb_pcb_address(prog, 1);
    if (write) {
        insert_part("U00001", "BOLT");
        insert_stock("U00001", "A1", "100");
        insert_stock("U00001", "B2", "7");
        insert_part("U00002", "NUT");
        insert_stock("U00002", "A1", "55");
        insert_part("U00003", "WASHER");
        /* a replace, so the verify step sees a record that was written twice */
        char io[21], q[40];
        snprintf(q, sizeof q, "PART    (PARTNO  = U00003)");
        oliviadb_set_argc(4);
        CBLTDLI("GHU ", pcb, io, q);
        expect("GHU U00003", "  ");
        snprintf(io, sizeof io, "%-6s%-14s", "U00003", "WASHER M8");
        oliviadb_set_argc(3);
        CBLTDLI("REPL", pcb, io);
        expect("REPL U00003", "  ");
    } else {
        read_part("U00001", "BOLT");
        read_part("U00002", "NUT");
        read_part("U00003", "WASHER M8");
        /* hierarchic order from the start: 3 parts and 3 stock segments, then GB */
        char io[21];
        int parts = 0, stocks = 0, rc;
        oliviadb_set_argc(3);
        CBLTDLI("GU  ", pcb, io);
        rc = returned();
        while (rc) {
            if (memcmp(pcb + 20, "PART    ", 8) == 0) parts++;
            else if (memcmp(pcb + 20, "STOCK   ", 8) == 0) stocks++;
            oliviadb_set_argc(3);
            CBLTDLI("GN  ", pcb, io);
            rc = returned();
        }
        expect("end of database after the walk", "GB");
        printf("%s dli-upgrade: walk saw %d parts and %d stock segments (want 3 and 3)\n",
               parts == 3 && stocks == 3 ? "ok  " : "FAIL", parts, stocks);
        if (parts != 3 || stocks != 3) failed = 1;
        insert_part("U00009", "NEW");
        read_part("U00009", "NEW");
        oliviadb_set_argc(4);
        char again[21];
        snprintf(again, sizeof again, "%-6s%-14s", "U00001", "BOLT");
        CBLTDLI("ISRT", pcb, again, "PART     ");
        expect("a part of the old release exists (II)", "II");
    }
    if (oliviadb_terminate(prog) != 0) {
        printf("FAIL dli-upgrade: terminate: %s\n", oliviadb_last_error());
        failed = 1;
    }
    oliviadb_close(sys);
    printf("%s dli-upgrade %s\n", failed ? "FAIL" : "PASS", argv[1]);
    return failed;
}
