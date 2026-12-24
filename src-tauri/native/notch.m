#import <AppKit/AppKit.h>
#import <CoreGraphics/CoreGraphics.h>

/// The notch surface: watching for the pointer resting on the camera housing,
/// and placing the window that hangs from it.
///
/// Watching uses mouse-moved event monitors, which need no permission (only
/// keyboard monitors do), and never take an event away from anyone.

typedef void (*SamluNotchCallback)(int event);

enum { SamluNotchLeave = 0, SamluNotchEnter = 1, SamluNotchScreensChanged = 2, SamluNotchNeighborMoved = 3, SamluNotchPointed = 4 };
/// Rest: wings beside the housing. Moment: something finished, for a few
/// seconds. Open: the list, which takes clicks.
enum { SamluNotchModeHidden = 0, SamluNotchModeRest = 1, SamluNotchModeOpen = 2, SamluNotchModeMoment = 3 };

/// Skydive (OpenAI's own notch app) draws over the housing at times. What
/// Samlu opens then goes just below it; its wings stay beside the housing,
/// under Skydive's window. Recognised by bundle id and never touched.
static NSString *const samluNeighborBundle = @"com.openai.sky.dive";

/// Long enough that sweeping past on the way to a menu does nothing.
static const NSTimeInterval samluOpenDwell = 0.11;
/// A display without a housing opens from its bare top edge, which pointers
/// hit by accident far more often.
static const NSTimeInterval samluEdgeDwell = 0.32;
/// Forgives cutting a corner on the way into the panel.
static const NSTimeInterval samluCloseGrace = 0.26;

static __weak NSWindow *samluNotchWindow;
static SamluNotchCallback samluNotchCallback;
static BOOL samluNotchEnabled;
static int samluNotchMode = SamluNotchModeHidden;
/// The shape as drawn, from the top of the window.
static NSSize samluNotchBody;
/// How deep the neighbour reached when the window was last placed.
static double samluNotchDepth;
static int samluNotchTicks;
/// The pointer on the open list, from the window's top left; negative when it
/// is not on it.
static NSPoint samluNotchPointed = {-1.0, -1.0};
static NSTimer *samluDwellTimer;
static NSTimer *samluOpenTimer;
static NSDate *samluOutsideSince;

static BOOL samlu_screen_has_notch(NSScreen *screen) {
  if (@available(macOS 12.0, *)) {
    return screen.safeAreaInsets.top > 0.0;
  }
  return NO;
}

/// The camera housing in AppKit points, or a slim strip of the top edge on a
/// display that has none.
static NSRect samlu_notch_rect(NSScreen *screen) {
  NSRect frame = screen.frame;
  if (@available(macOS 12.0, *)) {
    if (samlu_screen_has_notch(screen)) {
      CGFloat height = screen.safeAreaInsets.top;
      CGFloat left = NSMaxX(screen.auxiliaryTopLeftArea);
      CGFloat right = NSMinX(screen.auxiliaryTopRightArea);
      if (right - left < 60.0) {
        left = NSMidX(frame) - 100.0;
        right = NSMidX(frame) + 100.0;
      }
      return NSMakeRect(left, NSMaxY(frame) - height, right - left, height);
    }
  }
  return NSMakeRect(NSMidX(frame) - 100.0, NSMaxY(frame) - 2.0, 200.0, 2.0);
}

/// How far below the top of `screen` the neighbouring notch app reaches, or 0
/// when it is not there. Window bounds and owners need no Screen Recording
/// permission.
double samlu_notch_neighbor_depth(NSScreen *screen) {
  NSRunningApplication *neighbor =
    [NSRunningApplication runningApplicationsWithBundleIdentifier:samluNeighborBundle].firstObject;
  if (neighbor == nil || screen == nil) {
    return 0.0;
  }
  CFArrayRef list = CGWindowListCopyWindowInfo(kCGWindowListOptionOnScreenOnly, kCGNullWindowID);
  if (list == NULL) {
    return 0.0;
  }
  NSArray *windows = CFBridgingRelease(list);
  CGFloat primaryTop = NSMaxY([NSScreen screens].firstObject.frame);
  CGFloat screenTop = primaryTop - NSMaxY(screen.frame);
  CGFloat middle = NSMidX(screen.frame);
  double depth = 0.0;
  for (NSDictionary *info in windows) {
    if ([info[(__bridge id)kCGWindowOwnerPID] intValue] != neighbor.processIdentifier) {
      continue;
    }
    NSNumber *alpha = info[(__bridge id)kCGWindowAlpha];
    if (alpha != nil && alpha.doubleValue <= 0.01) {
      continue;
    }
    CGRect bounds;
    CFDictionaryRef raw = (__bridge CFDictionaryRef)info[(__bridge id)kCGWindowBounds];
    if (raw == NULL || !CGRectMakeWithDictionaryRepresentation(raw, &bounds)) {
      continue;
    }
    BOOL atNotch = CGRectGetMinY(bounds) - screenTop < 60.0 &&
      CGRectGetMinX(bounds) < middle && CGRectGetMaxX(bounds) > middle;
    // A full-height window is a click catcher, not something drawn there.
    if (atNotch && bounds.size.height < NSHeight(screen.frame) * 0.6) {
      depth = MAX(depth, CGRectGetMaxY(bounds) - screenTop);
    }
  }
  return depth;
}

/// The drawn shape in screen coordinates.
static NSRect samlu_notch_body_rect(NSWindow *window) {
  NSRect frame = window.frame;
  return NSMakeRect(
    NSMidX(frame) - samluNotchBody.width / 2.0,
    NSMaxY(frame) - samluNotchBody.height,
    samluNotchBody.width,
    samluNotchBody.height
  );
}

static NSScreen *samlu_notch_screen_for_pointer(void) {
  NSPoint pointer = [NSEvent mouseLocation];
  for (NSScreen *screen in [NSScreen screens]) {
    if (NSMouseInRect(pointer, screen.frame, NO)) {
      return screen;
    }
  }
  return nil;
}

static NSScreen *samlu_built_in_notch_screen(void) {
  for (NSScreen *screen in [NSScreen screens]) {
    if (samlu_screen_has_notch(screen)) {
      return screen;
    }
  }
  return nil;
}

static BOOL samlu_pointer_on_notch(NSScreen **found) {
  NSScreen *screen = samlu_notch_screen_for_pointer();
  if (screen == nil) {
    return NO;
  }
  if (found != NULL) {
    *found = screen;
  }
  // The pointer stops at the last row of the screen, so the top edge counts.
  NSPoint pointer = [NSEvent mouseLocation];
  if (NSPointInRect(pointer, NSInsetRect(samlu_notch_rect(screen), 0.0, -1.0))) {
    return YES;
  }
  // The wings, and the news of something finished, open it as well.
  NSWindow *window = samluNotchWindow;
  return window != nil && window.isVisible &&
    (samluNotchMode == SamluNotchModeRest || samluNotchMode == SamluNotchModeMoment) &&
    NSPointInRect(pointer, NSInsetRect(samlu_notch_body_rect(window), 0.0, -1.0));
}

static void samlu_notch_stop_dwell(void) {
  [samluDwellTimer invalidate];
  samluDwellTimer = nil;
}

/// While the panel is open: clicks reach it only where it is drawn, so the
/// menu bar beside the housing stays usable, and it closes once the pointer
/// has been away for a moment.
static void samlu_notch_track_open(void) {
  NSWindow *window = samluNotchWindow;
  if (window == nil || samluNotchMode != SamluNotchModeOpen) {
    return;
  }
  NSPoint pointer = [NSEvent mouseLocation];
  NSRect body = samlu_notch_body_rect(window);
  BOOL onBody = NSPointInRect(pointer, body);
  if (window.ignoresMouseEvents == onBody) {
    window.ignoresMouseEvents = !onBody;
  }
  // A page in a window that is not the key one is never told the pointer
  // moved, and this window must not take the keyboard to learn it.
  NSPoint pointed = onBody
    ? NSMakePoint(pointer.x - NSMinX(window.frame), NSMaxY(window.frame) - pointer.y)
    : NSMakePoint(-1.0, -1.0);
  if (!NSEqualPoints(pointed, samluNotchPointed)) {
    samluNotchPointed = pointed;
    if (samluNotchCallback != NULL) {
      samluNotchCallback(SamluNotchPointed);
    }
  }

  NSScreen *screen = window.screen ?: [NSScreen mainScreen];
  NSRect notch = NSInsetRect(samlu_notch_rect(screen), -6.0, -1.0);
  NSRect corridor = NSMakeRect(
    NSMinX(notch) - 24.0,
    NSMaxY(body) - 1.0,
    NSWidth(notch) + 48.0,
    MAX(0.0, NSMaxY(screen.frame) - NSMaxY(body)) + 2.0
  );
  BOOL inside = NSPointInRect(pointer, NSInsetRect(body, -10.0, -10.0)) ||
    NSPointInRect(pointer, notch) || NSPointInRect(pointer, corridor);
  if (inside) {
    samluOutsideSince = nil;
    return;
  }
  if (samluOutsideSince == nil) {
    samluOutsideSince = [NSDate date];
  } else if (-samluOutsideSince.timeIntervalSinceNow >= samluCloseGrace) {
    samluOutsideSince = nil;
    if (samluNotchCallback != NULL) {
      samluNotchCallback(SamluNotchLeave);
    }
  }
}

static void samlu_notch_pointer_moved(void) {
  if (samluNotchMode == SamluNotchModeOpen) {
    samlu_notch_track_open();
    return;
  }
  NSScreen *screen = nil;
  // A held button is a drag or a menu being used, not a glance at the notch.
  if (!samluNotchEnabled || [NSEvent pressedMouseButtons] != 0 || !samlu_pointer_on_notch(&screen)) {
    samlu_notch_stop_dwell();
    return;
  }
  if (samluDwellTimer != nil) {
    return;
  }
  NSTimeInterval dwell = samlu_screen_has_notch(screen) ? samluOpenDwell : samluEdgeDwell;
  samluDwellTimer = [NSTimer timerWithTimeInterval:dwell repeats:NO block:^(NSTimer *timer) {
    (void)timer;
    samluDwellTimer = nil;
    if (samluNotchEnabled && samluNotchMode != SamluNotchModeOpen &&
        samlu_pointer_on_notch(NULL) && samluNotchCallback != NULL) {
      samluNotchCallback(SamluNotchEnter);
    }
  }];
  [[NSRunLoop mainRunLoop] addTimer:samluDwellTimer forMode:NSRunLoopCommonModes];
}

/// Starts watching the pointer. Call once, with the notch window.
void samlu_notch_watch(void *windowPointer, SamluNotchCallback callback) {
  if (windowPointer == NULL) {
    return;
  }
  dispatch_async(dispatch_get_main_queue(), ^{
    samluNotchWindow = (__bridge NSWindow *)windowPointer;
    BOOL watching = samluNotchCallback != NULL;
    samluNotchCallback = callback;
    if (watching) {
      return;
    }
    NSEventMask moved = NSEventMaskMouseMoved | NSEventMaskLeftMouseDragged;
    [NSEvent addGlobalMonitorForEventsMatchingMask:moved handler:^(NSEvent *event) {
      (void)event;
      samlu_notch_pointer_moved();
    }];
    [NSEvent addLocalMonitorForEventsMatchingMask:moved handler:^NSEvent *(NSEvent *event) {
      samlu_notch_pointer_moved();
      return event;
    }];
    [NSNotificationCenter.defaultCenter
      addObserverForName:NSApplicationDidChangeScreenParametersNotification
                  object:nil
                   queue:NSOperationQueue.mainQueue
              usingBlock:^(NSNotification *note) {
                (void)note;
                if (samluNotchCallback != NULL) {
                  samluNotchCallback(SamluNotchScreensChanged);
                }
              }];
  });
}

void samlu_notch_set_enabled(bool enabled) {
  dispatch_async(dispatch_get_main_queue(), ^{
    samluNotchEnabled = enabled;
    if (!enabled) {
      samlu_notch_stop_dwell();
    }
  });
}

/// Where the pointer is on the open list. Main thread only.
void samlu_notch_pointed(double *out) {
  out[0] = samluNotchPointed.x;
  out[1] = samluNotchPointed.y;
}

/// The size of the shape as drawn, housing included.
void samlu_notch_set_body(double width, double height) {
  dispatch_async(dispatch_get_main_queue(), ^{
    samluNotchBody = NSMakeSize(width, height);
    samlu_notch_track_open();
  });
}

/// Places the window for `mode` and shows it, or hides it. Writes the
/// housing's width and height and whether the panel hangs from it (rather
/// than floating below a neighbour or on a plain display). Returns false when
/// there is nowhere to show that mode.
bool samlu_notch_present(
  void *windowPointer,
  int mode,
  double width,
  double height,
  double *out
) {
  if (windowPointer == NULL || out == NULL) {
    return false;
  }
  __block BOOL shown = NO;
  void (^present)(void) = ^{
    NSWindow *window = (__bridge NSWindow *)windowPointer;
    NSScreen *screen = nil;
    if (mode == SamluNotchModeOpen) {
      screen = samlu_notch_screen_for_pointer() ?: [NSScreen mainScreen];
    } else if (mode == SamluNotchModeMoment) {
      // Where the person is working, not where the pointer was left.
      screen = [NSScreen mainScreen];
    } else if (mode == SamluNotchModeRest) {
      screen = samlu_built_in_notch_screen();
    }
    double depth = samlu_notch_neighbor_depth(screen);
    BOOL notched = screen != nil && samlu_screen_has_notch(screen);
    // At rest the neighbour simply covers the wings while it shows something.
    BOOL attached = notched && (depth <= 0.0 || mode == SamluNotchModeRest);
    if (screen == nil) {
      samluNotchMode = SamluNotchModeHidden;
      [samluOpenTimer invalidate];
      samluOpenTimer = nil;
      [window orderOut:nil];
      return;
    }

    NSRect notch = samlu_notch_rect(screen);
    out[0] = NSWidth(notch);
    out[1] = attached ? NSHeight(notch) : 0.0;
    out[2] = attached ? 1.0 : 0.0;

    // The window is larger than the shape in it and stays that size, so the
    // shape can change without the window moving; only the shape takes clicks.
    CGFloat top = NSMaxY(screen.frame);
    if (!attached) {
      top -= depth > 0.0 ? depth + 6.0 : 6.0;
    }
    CGFloat fullHeight = height + out[1];
    CGFloat center = notched ? NSMidX(notch) : NSMidX(screen.frame);
    NSRect frame = NSMakeRect(round(center - width / 2.0), top - fullHeight, width, fullHeight);
    samluNotchDepth = depth;
    if (mode != SamluNotchModeOpen) {
      // Until the page says what it drew.
      samluNotchBody = NSMakeSize(NSWidth(notch), out[1]);
    }
    window.hidesOnDeactivate = NO;
    window.animationBehavior = NSWindowAnimationBehaviorNone;
    // Above the strip a full screen app draws across the menu bar's row, and
    // well below menus.
    window.level = NSStatusWindowLevel + 2;
    // The same in every mode: a window that changes these while it is on
    // screen stays in the Space it was in.
    NSWindowCollectionBehavior behavior =
      NSWindowCollectionBehaviorCanJoinAllSpaces |
      NSWindowCollectionBehaviorStationary |
      NSWindowCollectionBehaviorIgnoresCycle |
      NSWindowCollectionBehaviorFullScreenAuxiliary;
    if (@available(macOS 13.0, *)) {
      behavior |= NSWindowCollectionBehaviorCanJoinAllApplications;
    }
    if (window.collectionBehavior != behavior) {
      window.collectionBehavior = behavior;
    }
    window.ignoresMouseEvents = YES;
    [window setFrame:frame display:YES animate:NO];
    [window orderFrontRegardless];

    samluNotchMode = mode;
    [samluOpenTimer invalidate];
    samluOpenTimer = nil;
    samluOutsideSince = nil;
    samluNotchPointed = NSMakePoint(-1.0, -1.0);
    if (mode == SamluNotchModeOpen) {
      // Events over another app's window, or none at all, must not leave the
      // panel stuck open.
      samluOpenTimer = [NSTimer timerWithTimeInterval:0.033 repeats:YES block:^(NSTimer *timer) {
        (void)timer;
        samlu_notch_track_open();
        // The neighbour may open on the same hover, a moment later.
        if (++samluNotchTicks % 8 == 0 && samluNotchMode == SamluNotchModeOpen && samluNotchCallback != NULL) {
          double now = samlu_notch_neighbor_depth(samluNotchWindow.screen);
          if (fabs(now - samluNotchDepth) > 1.0) {
            samluNotchDepth = now;
            samluNotchCallback(SamluNotchNeighborMoved);
          }
        }
      }];
      [[NSRunLoop mainRunLoop] addTimer:samluOpenTimer forMode:NSRunLoopCommonModes];
    }
    shown = YES;
  };
  if ([NSThread isMainThread]) {
    present();
  } else {
    dispatch_sync(dispatch_get_main_queue(), present);
  }
  return shown == YES;
}

/// Hides the window; the pointer may open it again.
void samlu_notch_hide(void *windowPointer) {
  if (windowPointer == NULL) {
    return;
  }
  dispatch_async(dispatch_get_main_queue(), ^{
    samluNotchMode = SamluNotchModeHidden;
    [samluOpenTimer invalidate];
    samluOpenTimer = nil;
    [(__bridge NSWindow *)windowPointer orderOut:nil];
  });
}
