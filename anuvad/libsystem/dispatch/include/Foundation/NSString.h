/*
 * The part of Foundation's NSString that libdispatch's object.m and data.m
 * name, for building libdispatch into libSystem before Anuvad's Foundation
 * headers exist (ADR-A007, step 4). libdispatch only sends these messages
 * at run time, to the NSString class it looks up by name; it never links
 * Foundation.
 */
#ifndef _ANUVAD_DISPATCH_NSSTRING_H_
#define _ANUVAD_DISPATCH_NSSTRING_H_

#include <objc/NSObject.h>
#include <objc/NSObjCRuntime.h>

typedef struct _NSZone NSZone;

#define NS_RETURNS_INNER_POINTER __attribute__((objc_returns_inner_pointer))

typedef struct _NSRange {
	NSUInteger location;
	NSUInteger length;
} NSRange;
typedef NSRange *NSRangePointer;

static inline NSRange NSMakeRange(NSUInteger loc, NSUInteger len)
{
	NSRange r = { loc, len };
	return r;
}

typedef NSUInteger NSStringEncoding;
#define NSUTF8StringEncoding ((NSStringEncoding)4)
typedef NSUInteger NSStringEncodingConversionOptions;

@interface NSString : NSObject
+ (instancetype)stringWithUTF8String:(const char *)s;
+ (instancetype)stringWithFormat:(NSString *)format, ...;
- (NSUInteger)length;
- (BOOL)getBytes:(void *)buffer maxLength:(NSUInteger)maxBufferCount usedLength:(NSUInteger *)usedBufferCount
		encoding:(NSStringEncoding)encoding options:(NSStringEncodingConversionOptions)options
		range:(NSRange)range remainingRange:(NSRangePointer)leftover;
@end

#endif
