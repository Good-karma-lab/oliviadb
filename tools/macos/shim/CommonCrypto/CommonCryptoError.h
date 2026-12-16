/* SPDX-License-Identifier: Apache-2.0 */
/* The cross build on Linux (OliviaDB/oliviadb#372) has no macOS SDK: zig ships libSystem's
   headers and link stubs, but not CommonCrypto's. mimalloc (a dependency of libmimalloc-sys) includes
   this header on macOS 10.15 and later and calls CCRandomGenerateBytes, which libSystem exports.
   This file and CommonRandom.h declare just that one function and its success code, written
   from its public interface (a status of type int32_t, zero meaning success); nothing is copied
   from an SDK. */
#ifndef OLIVIADB_SHIM_COMMONCRYPTOERROR_H
#define OLIVIADB_SHIM_COMMONCRYPTOERROR_H
#include <stdint.h>
typedef int32_t CCCryptorStatus;
enum { kCCSuccess = 0 };
#endif
