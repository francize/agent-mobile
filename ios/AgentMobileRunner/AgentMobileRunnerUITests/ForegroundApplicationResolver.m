/**
 * Foreground application discovery is adapted from Appium WebDriverAgent
 * commit dd59a24c469de617925ee2bc9fb2e1783ea372b4. See UPSTREAM_PATCHES.md.
 *
 * Copyright (c) 2015-present, Facebook, Inc. All rights reserved.
 *
 * Redistribution and use in source and binary forms, with or without
 * modification, are permitted provided that the following conditions are met:
 *
 *  * Redistributions of source code must retain the above copyright notice,
 *    this list of conditions and the following disclaimer.
 *
 *  * Redistributions in binary form must reproduce the above copyright
 *    notice, this list of conditions and the following disclaimer in the
 *    documentation and/or other materials provided with the distribution.
 *
 *  * Neither the name Facebook nor the names of its contributors may be used
 *    to endorse or promote products derived from this software without
 *    specific prior written permission.
 *
 * THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS"
 * AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
 * IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE
 * ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER OR CONTRIBUTORS BE
 * LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR
 * CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF
 * SUBSTITUTE GOODS OR SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS
 * INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN
 * CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE)
 * ARISING IN ANY WAY OUT OF THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF THE
 * POSSIBILITY OF SUCH DAMAGE.
 */

#import "ForegroundApplicationResolver.h"
#import <UIKit/UIKit.h>

@implementation ForegroundApplicationResolver

+ (nullable id)resultOfSelectorNamed:(NSString *)name onTarget:(id)target
{
  SEL selector = NSSelectorFromString(name);
  if (nil == target || ![target respondsToSelector:selector]) {
    return nil;
  }
#pragma clang diagnostic push
#pragma clang diagnostic ignored "-Warc-performSelector-leaks"
  return [target performSelector:selector];
#pragma clang diagnostic pop
}

+ (nullable XCUIApplication *)applicationForProcessIdentifier:(int)processIdentifier
                                                       tracker:(id)tracker
{
  SEL selector = NSSelectorFromString(@"monitoredApplicationWithProcessIdentifier:");
  NSMethodSignature *signature = [tracker methodSignatureForSelector:selector];
  if (nil == signature || signature.numberOfArguments < 3) {
    return nil;
  }

  NSInvocation *invocation = [NSInvocation invocationWithMethodSignature:signature];
  invocation.target = tracker;
  invocation.selector = selector;
  [invocation setArgument:&processIdentifier atIndex:2];
  [invocation invoke];

  __unsafe_unretained XCUIApplication *application = nil;
  [invocation getReturnValue:&application];
  return application;
}

+ (nullable NSNumber *)processIdentifierForElement:(id)element
{
  id processIdentifier = [element valueForKey:@"processIdentifier"];
  return [processIdentifier isKindOfClass:NSNumber.class] ? processIdentifier : nil;
}

+ (nullable NSNumber *)onScreenProcessIdentifier
{
  Class daemonSessionClass = NSClassFromString(@"XCTRunnerDaemonSession");
  id daemonSession = [self resultOfSelectorNamed:@"sharedSession"
                                        onTarget:daemonSessionClass];
  id daemonProxy = [self resultOfSelectorNamed:@"daemonProxy" onTarget:daemonSession];
  SEL selector = NSSelectorFromString(@"_XCT_requestElementAtPoint:reply:");
  NSMethodSignature *signature = [daemonProxy methodSignatureForSelector:selector];
  if (nil == signature || signature.numberOfArguments < 4) {
    return nil;
  }

  CGSize screenSize = UIScreen.mainScreen.bounds.size;
  CGFloat pointDistance = MIN(screenSize.width, screenSize.height) * (CGFloat)0.2;
  CGPoint detectionPoint = CGPointMake(pointDistance, pointDistance);
  dispatch_semaphore_t semaphore = dispatch_semaphore_create(0);
  __block NSNumber *detectedProcessIdentifier = nil;
  id reply = [^(id element, NSError *error) {
    if (nil == error && nil != element) {
      detectedProcessIdentifier = [self processIdentifierForElement:element];
    }
    dispatch_semaphore_signal(semaphore);
  } copy];

  NSInvocation *invocation = [NSInvocation invocationWithMethodSignature:signature];
  invocation.target = daemonProxy;
  invocation.selector = selector;
  [invocation setArgument:&detectionPoint atIndex:2];
  [invocation setArgument:&reply atIndex:3];
  [invocation retainArguments];
  [invocation invoke];
  dispatch_semaphore_wait(
      semaphore,
      dispatch_time(DISPATCH_TIME_NOW, (int64_t)(0.3 * NSEC_PER_SEC))
  );
  return detectedProcessIdentifier;
}

+ (nullable XCUIApplication *)foregroundApplication
{
  @try {
    id accessibilityClient = [self resultOfSelectorNamed:@"accessibilityInterface"
                                                onTarget:XCUIDevice.sharedDevice];
    NSArray *activeApplications = [self resultOfSelectorNamed:@"activeApplications"
                                                     onTarget:accessibilityClient];
    id processTracker = [self resultOfSelectorNamed:@"applicationProcessTracker"
                                           onTarget:accessibilityClient];
    if (![activeApplications isKindOfClass:NSArray.class] || nil == processTracker) {
      return nil;
    }

    NSNumber *onScreenProcessIdentifier = activeApplications.count > 1
        ? [self onScreenProcessIdentifier]
        : nil;
    if (nil != onScreenProcessIdentifier) {
      for (id applicationElement in activeApplications) {
        NSNumber *processIdentifier = [self processIdentifierForElement:applicationElement];
        if ([processIdentifier isEqualToNumber:onScreenProcessIdentifier]) {
          XCUIApplication *application = [self applicationForProcessIdentifier:processIdentifier.intValue
                                                                        tracker:processTracker];
          if (nil != application) {
            return application;
          }
        }
      }
    }

    // Match WDA's most-recent fallback when the on-screen point is unavailable.
    for (id applicationElement in activeApplications) {
      NSNumber *processIdentifier = [self processIdentifierForElement:applicationElement];
      if (nil == processIdentifier) {
        continue;
      }
      XCUIApplication *application = [self applicationForProcessIdentifier:processIdentifier.intValue
                                                                    tracker:processTracker];
      if (nil != application) {
        return application;
      }
    }
  } @catch (__unused NSException *exception) {
    // XCTest private APIs move between Xcode releases. The Swift caller has a
    // public SpringBoard fallback so a compatibility change stays non-fatal.
  }
  return nil;
}

@end
