/* SPDX-License-Identifier: Apache-2.0 */
/* Host of the GnuCOBOL tests (c_abi.rs, cobol_argument_count): defines a one-segment database,
 * schedules its PSB for ASCII data and calls the COBOL program DLIPGM with the PCB.
 * usage: cobol_host <store directory> */
#include <stddef.h>
#include <libcob.h>
#include <stdio.h>
#include <string.h>
#include "oliviadb_dli.h"

extern int DLIPGM(void *pcb);

static const char DBD[] =
    "         DBD   NAME=CNTDB,ACCESS=(HIDAM,VSAM)\n"
    "         SEGM  NAME=REC,PARENT=0,BYTES=20\n"
    "         FIELD NAME=(RKEY,SEQ,U),BYTES=4,START=1,TYPE=C\n";
static const char PSB[] =
    "         PCB   TYPE=DB,DBDNAME=CNTDB,PROCOPT=A,KEYLEN=4\n"
    "         SENSEG NAME=REC,PARENT=0\n"
    "         PSBGEN LANG=COBOL,PSBNAME=CNTPSB\n";

int main(int argc, char **argv) {
    if (argc < 2) return 2;
    cob_init(0, NULL);
    oliviadb_system *sys = oliviadb_open(argv[1], 1);
    if (!sys || oliviadb_define(sys, DBD, strlen(DBD)) != 0 || oliviadb_define(sys, PSB, strlen(PSB)) != 0) {
        fprintf(stderr, "%s\n", oliviadb_last_error());
        return 1;
    }
    oliviadb_program *prog = oliviadb_schedule(sys, "CNTPSB", OLIVIADB_RUNTIME_ASCII_BE);
    if (!prog) {
        fprintf(stderr, "%s\n", oliviadb_last_error());
        return 1;
    }
    oliviadb_set_current(prog);
    DLIPGM(oliviadb_pcb_address(prog, 1));
    int rc = oliviadb_terminate(prog);
    oliviadb_close(sys);
    return rc == 0 ? 0 : 1;
}
