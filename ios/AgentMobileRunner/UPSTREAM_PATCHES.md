# XCTest compatibility patch provenance and migration list

The owned Runner does not ship or link WebDriverAgent (WDA). WDA is the sole
permitted source upstream for XCTest compatibility work, and its license is
[BSD 3-Clause](https://github.com/appium/WebDriverAgent/blob/dd59a24c469de617925ee2bc9fb2e1783ea372b4/LICENSE).
The foreground-application resolver is the only imported behavior and retains
the upstream notice and complete BSD terms in its source file. Each entry below
records the exact upstream commit, affected symbols, local decision, and the
hardware evidence required before importing more private XCTest behavior.

## Migration status

### 0. Resolve the application currently visible on screen — adapted

- Upstream: Appium/WDA commit
  [`dd59a24c469de617925ee2bc9fb2e1783ea372b4`](https://github.com/appium/WebDriverAgent/tree/dd59a24c469de617925ee2bc9fb2e1783ea372b4),
  `XCUIApplication+FBHelpers.fb_activeApplication` and
  `FBXCAXClientProxy.monitoredApplicationWithProcessIdentifier:` (BSD 3-Clause).
- Local status: `ForegroundApplicationResolver` independently reduces that
  algorithm to dynamic selector calls for `activeApplications` and
  `applicationProcessTracker`. When XCTest reports multiple active processes,
  it asks the test-runner daemon for the accessibility element at WDA's default
  top-left detection point and matches that PID before using the most-recent
  fallback. When SpringBoard is there, it asks at a second point near the left
  edge, which the banner of a notification does not cover. Not yet tried on a
  phone. It catches private-API drift and finally falls back to the public
  SpringBoard handle. The owned Runner does not link WDA.
- Migration gate: the signed M1/M2 matrix must prove that a session started
  while a third-party app is already foregrounded can immediately snapshot,
  inspect, type, and tap that app before `/runner/launchApp` is called.

### 0a. Private XCTest names used beside it — own work, not imported

- `_XCT_requestBundleIDForPID:reply:` of the test-runner daemon and `bundleID` of
  `XCUIApplication` name the application to bring back after a start, and the one
  a control tree belongs to. `hasKeyboardFocus` of a snapshot tells which field
  the keyboard types into; XCTest checks the same property before it types.
- `_performWithInteractionOptions:block:` of `XCUIApplication` skips the waits for
  an app that never stops moving, before and after typing. Without it, XCTest
  waits up to a minute each time.
- `isTruncatedValue` and `setDataSource:` of a snapshot, and `accessibilityInterface`
  of `XCUIDevice`, get the rest of a text of more than 512 characters.
- `deviceEventAndStateInterface` of `XCUIDevice` and its
  `updateDeviceOrientation:completion:` turn the phone without the same wait,
  which took a minute in Safari. Without them the public `orientation` is set.
- All of them are looked up at run time. Without them the Runner still works: it
  shows the home screen after a start, sends no bundle id, and refuses to type
  through `/runner/enterText`. A long text is then cut in what it reads.
- Status: run on an iPhone 14 Plus with iOS 27.3, built with Xcode 27.3.

### 1. Keep the long-lived Runner alive after an XCTest issue — adopted public part

- Upstream: Appium/WDA commit
  [`cafe47e9bea9649a0e9b4a2b96ca44434bbac411`](https://github.com/appium/WebDriverAgent/commit/cafe47e9bea9649a0e9b4a2b96ca44434bbac411),
  “Make sure the test is never going to be unexpectedly interrupted” (BSD
  3-Clause).
- Upstream symbols: `FBFailureProofTestCase.setUp`,
  `FBFailureProofTestCase._recordIssue`, and
  `XCTIssue+FBPatcher.shouldInterruptTest`.
- Local status: the public behavior is independently implemented by setting
  `AgentMobileRunnerUITests.continueAfterFailure = true`. The Objective-C
  private-selector swizzle is **not imported**.
- Migration gate: if the signed iOS 17/18 M1/M2 run shows XCTest terminating
  `testServe` after a recorded issue despite `continueAfterFailure`, port only
  the minimal `XCTIssue` guard, preserve the upstream BSD notice in the source,
  and add a reproducing interruption fixture first.

### 2. Load device-local XCTest frameworks on iOS 17 — build artifact watchlist

- Upstream: Appium/WDA commit
  [`ae6c842f3c4e7deb51fcc7a1a1045d4eeede69fd`](https://github.com/appium/WebDriverAgent/commit/ae6c842f3c4e7deb51fcc7a1a1045d4eeede69fd),
  “remove test frameworks in Frameworks and add device local references as
  rpath for real devices” (BSD 3-Clause).
- Upstream settings/artifacts: `ENABLE_TESTING_SEARCH_PATHS`, XCTest framework
  `LD_RUNPATH_SEARCH_PATHS`, and removal of `*-Runner.app/Frameworks/XC*.framework`.
- Local status: no WDA build setting is imported. The owned Runner is built by
  the selected local Xcode and is not redistributed as a universal prebuilt.
- Migration gate: inspect the signed M1 artifact and device launch log. If the
  app embeds `XC*.framework` or fails to resolve device-local XCTest libraries,
  add a deterministic artifact sanitizer/validator derived from this commit and
  retain its BSD notice.

### 3. Xcode 16 / iOS 18 quiescence selector change — not currently applicable

- Upstream: Appium/WDA commit
  [`2ccc436991ca880a1dfdec688dc8167008fe382d`](https://github.com/appium/WebDriverAgent/commit/2ccc436991ca880a1dfdec688dc8167008fe382d),
  “Update swizzling of `waitForQuiescenceIncludingAnimationsIdle:` API for
  Xcode16-beta5” (BSD 3-Clause).
- Upstream symbols: `XCUIApplicationProcess+FBQuiescence` and private XCTest
  compatibility headers/call sites.
- Local status: not applicable because AgentMobileRunner does not swizzle or
  call this private quiescence selector. Gestures use the public `XCUICoordinate`
  API.
- Migration gate: only revisit if the iOS 18 M2 matrix reproduces a gesture or
  snapshot hang attributable to quiescence. Do not import the complete WDA
  compatibility layer.

### 4. iOS 17 appearance setter — not applicable

- Upstream: Appium/WDA commit
  [`357a2cbca106daf42bc892b251802bfa00895598`](https://github.com/appium/WebDriverAgent/commit/357a2cbca106daf42bc892b251802bfa00895598),
  “set appearance in iOS 17+” (BSD 3-Clause).
- Local status: not applicable; the `/runner` contract has no appearance route.

### 5. iOS 18 limited-access system prompt — behavior watchlist

- Upstream: Appium/WDA commit
  [`98d79e7c3875424cb4b5fdee55bb079286a14b05`](https://github.com/appium/WebDriverAgent/commit/98d79e7c3875424cb4b5fdee55bb079286a14b05),
  “auto-handle iOS 18+ limited access permission prompt” (BSD 3-Clause).
- Local status: no generic alert monitor exists in the deliberately small
  Runner. Add a narrowly scoped public-XCTest handler only if the M2 application
  matrix demonstrates this prompt blocking a requested action.

## Hardware status

The simulator compile/tap gate and signed iOS 17/18 M1/M2 gates remain pending
because this workstation has Command Line Tools but not full Xcode or an Apple
signing account. A migration entry is not considered imported or validated
until its gate has a captured build/launch log and a regression test.
