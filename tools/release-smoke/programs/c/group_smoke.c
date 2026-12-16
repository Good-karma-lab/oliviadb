/* SPDX-License-Identifier: Apache-2.0
 * Release smoke: C ABI 18 and 19 (oliviadb_call_group_sync, oliviadb_call_reads), client mode only,
 * from the GitHub Release archive's liboliviadb_dli and oliviadb_dli.h, through oliviadb-server
 * (OLIVIADB_DLI_SERVER) on the DL/I quickstart's PARTDB and a PSB with two database PCBs
 * (PARTPSB2). Expected, as oliviadb_dli.h states them (and IMS Messages and Codes for the
 * status codes: blank success, II duplicate key, GB end of database): a group of ISRTs closed
 * by a commit point reports committed=1 with blank statuses; a duplicate commits nothing
 * (committed=0, status II for the member); two GUs through two PCBs in one request return both
 * segments; a GN through each keeps its own position and the GB of one does not stop the other;
 * a PCB twice, a get hold and a single member are refused with a negative result.
 * usage: group_smoke <part number prefix, 2 chars>
 * The prefix must sort after every part key the other smoke programs leave in the same store
 * (SL, SV, LP, LL): a GN after the prefix's last part is GB only when no later key exists, and
 * a later key is a part returned with a blank status, not a defect of the grouped read. */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include "oliviadb_dli.h"

static int failed;

static void check(int ok, const char *what) {
    printf("%s c-group: %s%s%s\n", ok ? "ok  " : "FAIL", what, ok ? "" : ": ", ok ? "" : oliviadb_last_error());
    if (!ok) failed = 1;
}

int main(int argc, char **argv) {
    if (argc < 2 || !getenv("OLIVIADB_DLI_SERVER")) return 2;
    oliviadb_system *sys = oliviadb_open("unused", 1);
    if (!sys || oliviadb_load_library(sys, "lib") != 0) {
        fprintf(stderr, "open: %s\n", oliviadb_last_error());
        return 1;
    }
    check(oliviadb_abi_version() >= 19, "C ABI 19 or later");
    oliviadb_program *p = oliviadb_schedule(sys, "PARTPSB2", OLIVIADB_RUNTIME_ASCII_LE);
    if (!p) {
        fprintf(stderr, "schedule: %s\n", oliviadb_last_error());
        return 1;
    }
    oliviadb_set_current(p);
    unsigned char *pa = oliviadb_pcb_address(p, 1), *pb = oliviadb_pcb_address(p, 2);
    char k1[7], k2[7], row1[21], row2[21], dup[21], ssa[10] = "PART     ";
    snprintf(k1, sizeof k1, "%.2s0001", argv[1]);
    snprintf(k2, sizeof k2, "%.2s0002", argv[1]);
    snprintf(row1, sizeof row1, "%-6s%-14s", k1, "BOLT");
    snprintf(row2, sizeof row2, "%-6s%-14s", k2, "NUT");
    snprintf(dup, sizeof dup, "%-6s%-14s", k2, "OTHER");

    /* ABI 18: an insert and its commit point in one request; a failing member commits nothing. */
    oliviadb_arg a1[] = {{row1, 20}, {ssa, 9}}, a2[] = {{row2, 20}, {ssa, 9}}, ad[] = {{dup, 20}, {ssa, 9}};
    unsigned char mask[46]; /* a database PCB mask: 36 bytes and the 10 of KEYLEN */
    int committed = -1;
    oliviadb_group_call one[] = {{{'I', 'S', 'R', 'T'}, a1, 2, mask, -99}};
    check(oliviadb_call_group_sync(p, 1, pa, sizeof mask, one, 1, &committed) == 1 && committed == 1 && one[0].status == 0,
          "insert and commit point in one request");
    oliviadb_group_call two[] = {{{'I', 'S', 'R', 'T'}, a2, 2, mask, -99}};
    check(oliviadb_call_group_sync(p, 1, pa, sizeof mask, two, 1, &committed) == 1 && committed == 1 && two[0].status == 0,
          "a second part and its commit point");
    oliviadb_group_call bad[] = {{{'I', 'S', 'R', 'T'}, ad, 2, mask, -99}};
    check(oliviadb_call_group_sync(p, 1, pa, sizeof mask, bad, 1, &committed) == 1 && committed == 0 && bad[0].status == (('I' << 8) | 'I'),
          "a duplicate key commits nothing (II)");

    /* ABI 19: GU through two PCBs in one request, then GN through both. */
    char ioa[20] = {0}, iob[20] = {0}, qa[40], qb[40];
    snprintf(qa, sizeof qa, "PART    (PARTNO  = %s)", k1);
    snprintf(qb, sizeof qb, "PART    (PARTNO  = %s)", k2);
    oliviadb_arg ra[] = {{ioa, 20}, {qa, 26}}, rb[] = {{iob, 20}, {qb, 26}};
    oliviadb_read_call rd[] = {
        {1, {'G', 'U', ' ', ' '}, pa, 46, ra, 2, -99},
        {2, {'G', 'U', ' ', ' '}, pb, 46, rb, 2, -99},
    };
    check(oliviadb_call_reads(p, rd, 2) == 2, "two GUs in one request");
    check(rd[0].status == 0 && memcmp(ioa, row1, 20) == 0, "PCB 1 holds the first part");
    check(rd[1].status == 0 && memcmp(iob, row2, 20) == 0, "PCB 2 holds the second part");
    /* GN: after the second part there is none (GB); after the first comes the second. The GB of
     * one member stops no other. */
    oliviadb_arg na[] = {{ioa, 20}}, nb[] = {{iob, 20}};
    oliviadb_read_call rd2[] = {
        {2, {'G', 'N', ' ', ' '}, pb, 46, nb, 1, -99},
        {1, {'G', 'N', ' ', ' '}, pa, 46, na, 1, -99},
    };
    check(oliviadb_call_reads(p, rd2, 2) == 2, "two GNs in one request");
    check(rd2[0].status == (('G' << 8) | 'B') && memcmp(pb + 10, "GB", 2) == 0, "PCB 2: GB after the last part");
    check(rd2[1].status == 0 && memcmp(ioa, row2, 20) == 0, "PCB 1: GN gives the second part");
    /* Refused before anything runs. */
    oliviadb_read_call same[] = {
        {1, {'G', 'U', ' ', ' '}, pa, 46, ra, 2, -99},
        {1, {'G', 'U', ' ', ' '}, pa, 46, ra, 2, -99},
    };
    check(oliviadb_call_reads(p, same, 2) < 0, "a PCB twice is refused");
    oliviadb_read_call hold[] = {
        {1, {'G', 'H', 'U', ' '}, pa, 46, ra, 2, -99},
        {2, {'G', 'U', ' ', ' '}, pb, 46, rb, 2, -99},
    };
    check(oliviadb_call_reads(p, hold, 2) < 0, "a get hold is refused");
    check(oliviadb_call_reads(p, rd, 1) < 0, "one member is refused");
    check(oliviadb_terminate(p) == 0, "terminate");
    oliviadb_close(sys);
    printf("%s c-group\n", failed ? "FAIL" : "PASS");
    return failed;
}
