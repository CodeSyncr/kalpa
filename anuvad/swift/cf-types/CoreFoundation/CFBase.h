/* Build-only: see CoreFoundation.h. */
#ifndef ANUVAD_CF_TYPES_CFBASE_H
#define ANUVAD_CF_TYPES_CFBASE_H

#include <stdbool.h>
#include <stdint.h>

typedef unsigned char Boolean;
typedef signed long CFIndex;
typedef unsigned long CFTypeID;
typedef unsigned long CFHashCode;
typedef unsigned long CFOptionFlags;
typedef const void *CFTypeRef;
typedef const struct __CFAllocator *CFAllocatorRef;
typedef const struct __CFString *CFStringRef;
typedef struct __CFString *CFMutableStringRef;
typedef const struct __CFDictionary *CFDictionaryRef;
typedef struct __CFError *CFErrorRef;

#endif
