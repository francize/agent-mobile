#import <XCTest/XCTest.h>

NS_ASSUME_NONNULL_BEGIN

@interface ForegroundApplicationResolver : NSObject

+ (nullable XCUIApplication *)foregroundApplication
    NS_SWIFT_NAME(foregroundApplication());

+ (nullable NSString *)bundleIdentifierOfApplication:(XCUIApplication *)application
    NS_SWIFT_NAME(bundleIdentifier(of:));

/// Also when the process is not in front.
+ (nullable NSString *)bundleIdentifierOfProcess:(int)processIdentifier
    NS_SWIFT_NAME(bundleIdentifier(ofProcess:));

@end

NS_ASSUME_NONNULL_END
