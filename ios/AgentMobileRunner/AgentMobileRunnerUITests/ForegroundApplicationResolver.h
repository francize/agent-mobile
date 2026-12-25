#import <XCTest/XCTest.h>

NS_ASSUME_NONNULL_BEGIN

@interface ForegroundApplicationResolver : NSObject

+ (nullable XCUIApplication *)foregroundApplication
    NS_SWIFT_NAME(foregroundApplication());

@end

NS_ASSUME_NONNULL_END
