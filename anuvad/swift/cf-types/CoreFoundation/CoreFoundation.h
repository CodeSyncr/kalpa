/*
 * Build-only (anuvad/swift/build.sh): the CoreFoundation types the Swift
 * runtime's Objective-C interop names (ErrorObject.h, SwiftObject.mm and the
 * stubs), laid out as on a Mac. The runtime calls no CoreFoundation function
 * by name: the few it uses it looks up with dlsym when it needs them. Anuvad's
 * real CoreFoundation and its headers come with Foundation.
 */
#ifndef ANUVAD_CF_TYPES_COREFOUNDATION_H
#define ANUVAD_CF_TYPES_COREFOUNDATION_H

/* The standard C headers a Mac's CoreFoundation.h brings in, which code
 * including it may count on. */
#include <assert.h>
#include <ctype.h>
#include <errno.h>
#include <float.h>
#include <inttypes.h>
#include <limits.h>
#include <locale.h>
#include <math.h>
#include <setjmp.h>
#include <signal.h>
#include <stdarg.h>
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>

#include <CoreFoundation/CFBase.h>

#endif
