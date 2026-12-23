/*
 * Build-only (anuvad/swift/build.sh): the Foundation classes the Swift
 * runtime's Objective-C interop names. As on a Mac, libswiftCore doesn't
 * link Foundation: it finds these classes by name (objc_lookUpClass) when it
 * needs them, so only their declarations, and the few messages it sends to
 * them, are here. Anuvad's real Foundation comes later.
 */
#ifndef ANUVAD_CF_TYPES_FOUNDATION_H
#define ANUVAD_CF_TYPES_FOUNDATION_H

#import <objc/NSObject.h>
#include <CoreFoundation/CoreFoundation.h>

typedef struct _NSZone NSZone;

@class NSArray, NSBundle, NSCoder, NSDictionary, NSError, NSString;

@protocol NSCopying
- (id)copyWithZone:(NSZone *)zone;
@end

@interface NSString : NSObject <NSCopying>
@property(readonly, copy) NSString *decomposedStringWithCanonicalMapping;
@end

@interface NSDictionary : NSObject <NSCopying>
+ (instancetype)dictionary;
@end

@interface NSArray : NSObject <NSCopying>
@end

@interface NSError : NSObject <NSCopying>
@end

@interface NSNull : NSObject
+ (NSNull *)null;
@end

@interface NSCoder : NSObject
@end

@interface NSBundle : NSObject
+ (NSBundle *)bundleForClass:(Class)aClass;
@end

#endif
