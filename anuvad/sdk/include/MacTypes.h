/* Anuvad's MacTypes.h (ADR-A004, ADR-A007): the classic Mac types that
 * other headers and Swift's Darwin overlay name (OSStatus, Boolean, UInt32,
 * FourCharCode...), with a Mac's sizes on 64-bit CPUs. On a Mac this header
 * comes from Apple's CarbonHeaders, which A004 doesn't cover. */
#ifndef __MACTYPES__
#define __MACTYPES__

#include <stdint.h>

typedef unsigned char UInt8;
typedef signed char SInt8;
typedef unsigned short UInt16;
typedef signed short SInt16;
typedef unsigned int UInt32;
typedef signed int SInt32;
typedef unsigned long long UInt64;
typedef signed long long SInt64;
typedef UInt64 UnsignedWide;
typedef SInt64 wide;

typedef SInt32 Fixed;
typedef Fixed *FixedPtr;
typedef SInt32 Fract;
typedef Fract *FractPtr;
typedef UInt32 UnsignedFixed;
typedef SInt16 ShortFixed;
typedef float Float32;
typedef double Float64;

typedef char *Ptr;
typedef Ptr *Handle;
typedef long Size;

typedef SInt16 OSErr;
typedef SInt32 OSStatus;
typedef void *LogicalAddress;
typedef const void *ConstLogicalAddress;
typedef void *PhysicalAddress;
typedef UInt8 *BytePtr;
typedef unsigned long ByteCount;
typedef unsigned long ByteOffset;
typedef UInt32 OptionBits;
typedef unsigned long ItemCount;
typedef UInt32 PBVersion;
typedef SInt16 ScriptCode;
typedef SInt16 LangCode;
typedef SInt16 RegionCode;
typedef UInt32 FourCharCode;
typedef FourCharCode OSType;
typedef FourCharCode ResType;
typedef OSType *OSTypePtr;
typedef ResType *ResTypePtr;

typedef unsigned char Boolean;

typedef long (*ProcPtr)(void);
typedef ProcPtr *ProcHandle;

typedef UInt16 UniChar;
typedef UInt32 UniCharCount;
typedef UniChar *UniCharPtr;
typedef UniCharCount *UniCharCountPtr;
typedef unsigned char Str255[256];
typedef unsigned char Str63[64];
typedef unsigned char Str32[33];
typedef unsigned char Str31[32];
typedef unsigned char Str27[28];
typedef unsigned char Str15[16];
typedef unsigned char *StringPtr;
typedef StringPtr *StringHandle;
typedef const unsigned char *ConstStringPtr;
typedef const unsigned char *ConstStr255Param;
typedef UInt32 UTF32Char;
typedef UInt16 UTF16Char;
typedef UInt8 UTF8Char;

enum {
	kNilOptions = 0,
	kVariableLengthArray = 1,
	kUnknownType = 0x3F3F3F3F
};

#endif /* __MACTYPES__ */
