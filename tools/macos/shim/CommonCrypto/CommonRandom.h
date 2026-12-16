/* SPDX-License-Identifier: Apache-2.0 */
/* See CommonCryptoError.h. */
#ifndef OLIVIADB_SHIM_COMMONRANDOM_H
#define OLIVIADB_SHIM_COMMONRANDOM_H
#include <stddef.h>
#include <stdint.h>
typedef int32_t CCRNGStatus;
CCRNGStatus CCRandomGenerateBytes(void *bytes, size_t count);
#endif
