#import <AppKit/AppKit.h>
#import <CoreGraphics/CoreGraphics.h>
#import <objc/runtime.h>

typedef void (*SamluColorCallback)(const char *);
static NSColorSampler *samluSampler;

/// See notch.m: how far down another notch app reaches, or 0.
double samlu_notch_neighbor_depth(NSScreen *screen);

/// Every Space, including other apps' full screen Spaces. The flags alone are
/// not enough there: macOS only admits a window that cannot activate its app,
/// so the overlays are nonactivating panels (samlu_begin_overlay_window).
static NSWindowCollectionBehavior samlu_overlay_behavior(void) {
  NSWindowCollectionBehavior behavior =
    NSWindowCollectionBehaviorCanJoinAllSpaces |
    NSWindowCollectionBehaviorTransient |
    NSWindowCollectionBehaviorIgnoresCycle |
    NSWindowCollectionBehaviorFullScreenAuxiliary;
  if (@available(macOS 13.0, *)) {
    behavior |= NSWindowCollectionBehaviorCanJoinAllApplications;
  }
  return behavior;
}

/// NSPanel closes itself on Escape, which would destroy the Tauri window. The
/// overlay pages handle Escape themselves.
static void samlu_panel_cancel(id self, SEL _cmd, id sender) {
  (void)self;
  (void)_cmd;
  (void)sender;
}

/// An NSPanel class carrying the ivars and overrides of Tauri's window class,
/// so Tauri can drive an overlay that is a panel. While Settings is open Samlu
/// is a regular app, and macOS then keeps its plain windows off other apps'
/// full screen Spaces and never gives them the keyboard there.
///
/// NSPanel adds no ivars to NSWindow, so the copied ivars sit at the offsets
/// Tauri's class uses. Anything else returns Nil and the window stays plain.
static Class samlu_overlay_panel_class(Class windowClass) {
  static NSMutableDictionary<NSString *, id> *panels;
  if (panels == nil) {
    panels = [NSMutableDictionary dictionary];
  }
  NSString *name = [@"SamluPanel_" stringByAppendingString:NSStringFromClass(windowClass)];
  id known = panels[name];
  if (known != nil) {
    return known == [NSNull null] ? Nil : (Class)known;
  }
  panels[name] = [NSNull null];
  if (class_getSuperclass(windowClass) != [NSWindow class] ||
      class_getInstanceSize([NSPanel class]) != class_getInstanceSize([NSWindow class])) {
    return Nil;
  }
  Class panel = objc_allocateClassPair([NSPanel class], name.UTF8String, 0);
  if (panel == Nil) {
    return Nil;
  }

  unsigned int ivarCount = 0;
  Ivar *ivars = class_copyIvarList(windowClass, &ivarCount);
  for (unsigned int i = 0; i < ivarCount; i++) {
    const char *type = ivar_getTypeEncoding(ivars[i]);
    NSUInteger size = 0;
    NSUInteger alignment = 0;
    NSGetSizeAndAlignment(type, &size, &alignment);
    uint8_t alignmentLog2 = alignment > 1 ? (uint8_t)__builtin_ctzl(alignment) : 0;
    class_addIvar(panel, ivar_getName(ivars[i]), size, alignmentLog2, type);
  }
  unsigned int methodCount = 0;
  Method *methods = class_copyMethodList(windowClass, &methodCount);
  for (unsigned int i = 0; i < methodCount; i++) {
    class_addMethod(
      panel,
      method_getName(methods[i]),
      method_getImplementation(methods[i]),
      method_getTypeEncoding(methods[i])
    );
  }
  free(methods);
  class_addMethod(panel, @selector(cancel:), (IMP)samlu_panel_cancel, "v@:@");
  objc_registerClassPair(panel);

  BOOL sameLayout = class_getInstanceSize(panel) == class_getInstanceSize(windowClass);
  for (unsigned int i = 0; i < ivarCount && sameLayout; i++) {
    Ivar copy = class_getInstanceVariable(panel, ivar_getName(ivars[i]));
    sameLayout = copy != NULL && ivar_getOffset(copy) == ivar_getOffset(ivars[i]);
  }
  free(ivars);
  if (!sameLayout) {
    objc_disposeClassPair(panel);
    return Nil;
  }
  panels[name] = panel;
  return panel;
}

/// Set on the main thread while an overlay window is being built.
static BOOL samluBuildingOverlay;
static IMP samluWindowAllocWithZone;

/// Tauri's window class allocates a panel twin while an overlay is being
/// built. A window cannot become a panel after it is built: WebKit observes it
/// by then, and its class is a key-value observing subclass that cannot be
/// swapped without breaking those observers.
static id samlu_window_alloc_with_zone(id self, SEL _cmd, NSZone *zone) {
  Class windowClass = (Class)self;
  if (samluBuildingOverlay && [NSThread isMainThread]) {
    Class panel = samlu_overlay_panel_class(windowClass);
    if (panel != Nil) {
      windowClass = panel;
    }
  }
  return ((id (*)(id, SEL, NSZone *))samluWindowAllocWithZone)(windowClass, _cmd, zone);
}

/// Brackets building an overlay window on the main thread, so it is created as
/// a nonactivating panel.
void samlu_begin_overlay_window(void) {
  if (samluWindowAllocWithZone == NULL) {
    Class windowClass = objc_getClass("TaoWindow");
    if (windowClass == Nil) {
      NSLog(@"Samlu: no TaoWindow class; overlays will stay off full screen Spaces");
      return;
    }
    samluWindowAllocWithZone = class_getMethodImplementation(
      object_getClass([NSWindow class]),
      @selector(allocWithZone:)
    );
    class_addMethod(
      object_getClass(windowClass),
      @selector(allocWithZone:),
      (IMP)samlu_window_alloc_with_zone,
      "@@:^{_NSZone=}"
    );
  }
  samluBuildingOverlay = [NSThread isMainThread];
}

void samlu_end_overlay_window(void) {
  samluBuildingOverlay = NO;
}

static void samlu_make_overlay_panel(NSWindow *window) {
  if (![window isKindOfClass:[NSPanel class]]) {
    NSLog(@"Samlu: %@ (%@) is not a panel; it will stay off full screen Spaces",
          window.title, NSStringFromClass(object_getClass(window)));
    return;
  }
  window.styleMask |= NSWindowStyleMaskNonactivatingPanel;
}

static const void *samluRaisedKey = &samluRaisedKey;

static BOOL samlu_overlay_is_raised(NSWindow *window) {
  return objc_getAssociatedObject(window, samluRaisedKey) != nil;
}

static void samlu_apply_overlay_behavior(NSWindow *window) {
  // Status-level windows remain visible above normal and fullscreen app
  // content without activating Samlu or pulling focus from the editor. The
  // voice popup sits one tier higher: the launcher is key and re-ordered
  // front at the same level whenever it is clicked, which would otherwise
  // bury a capsule that appeared earlier.
  samlu_make_overlay_panel(window);
  window.level = samlu_overlay_is_raised(window) ? NSStatusWindowLevel + 1 : NSStatusWindowLevel;
  window.collectionBehavior = samlu_overlay_behavior();
  window.hidesOnDeactivate = NO;
  window.animationBehavior = NSWindowAnimationBehaviorNone;
}

static NSScreen *samlu_screen_under_pointer(void) {
  NSPoint pointer = [NSEvent mouseLocation];
  for (NSScreen *screen in [NSScreen screens]) {
    if (NSMouseInRect(pointer, screen.frame, NO)) {
      return screen;
    }
  }
  return [NSScreen mainScreen] ?: [[NSScreen screens] firstObject];
}

/// The display holding the window you are working in: the frontmost app's
/// frontmost on-screen window. The pointer is only a fallback, because after
/// Command-Tab, a Mission Control switch or a keyboard-driven focus change the
/// pointer is often still resting on another display.
///
/// Window bounds and owner come from the window server and need no Screen
/// Recording permission; only window titles would.
static NSScreen *samlu_active_screen(void) {
  NSRunningApplication *front = [[NSWorkspace sharedWorkspace] frontmostApplication];
  NSArray<NSScreen *> *screens = [NSScreen screens];
  if (front != nil && screens.count > 0) {
    pid_t pid = front.processIdentifier;
    CFArrayRef list = CGWindowListCopyWindowInfo(
      kCGWindowListOptionOnScreenOnly | kCGWindowListExcludeDesktopElements,
      kCGNullWindowID
    );
    if (list != NULL) {
      NSArray *windows = CFBridgingRelease(list);
      // Window-server bounds are top-left based on the primary display;
      // AppKit screen frames are bottom-left based on the same display.
      CGFloat primaryTop = NSMaxY(screens.firstObject.frame);
      // The list is ordered front to back, so the first normal-layer window
      // the app owns is the one it is showing you.
      for (NSDictionary *info in windows) {
        if ([info[(__bridge id)kCGWindowOwnerPID] intValue] != pid) {
          continue;
        }
        if ([info[(__bridge id)kCGWindowLayer] intValue] != 0) {
          continue;
        }
        CGRect bounds;
        CFDictionaryRef boundsInfo = (__bridge CFDictionaryRef)info[(__bridge id)kCGWindowBounds];
        if (boundsInfo == NULL || !CGRectMakeWithDictionaryRepresentation(boundsInfo, &bounds)) {
          continue;
        }
        if (bounds.size.width < 80 || bounds.size.height < 60) {
          continue;
        }
        NSPoint center = NSMakePoint(CGRectGetMidX(bounds), primaryTop - CGRectGetMidY(bounds));
        for (NSScreen *screen in screens) {
          if (NSPointInRect(center, screen.frame)) {
            return screen;
          }
        }
      }
    }
  }
  return samlu_screen_under_pointer();
}

/// Writes the active display's frame, in AppKit points, as x, y, width,
/// height. Callers anchor a whole session to it.
bool samlu_active_screen_frame(double *out) {
  if (out == NULL) {
    return false;
  }
  __block NSRect frame = NSZeroRect;
  void (^probe)(void) = ^{
    NSScreen *screen = samlu_active_screen();
    if (screen != nil) {
      frame = screen.frame;
    }
  };
  if ([NSThread isMainThread]) {
    probe();
  } else {
    dispatch_sync(dispatch_get_main_queue(), probe);
  }
  if (NSIsEmptyRect(frame)) {
    return false;
  }
  out[0] = frame.origin.x;
  out[1] = frame.origin.y;
  out[2] = frame.size.width;
  out[3] = frame.size.height;
  return true;
}

/// Sets an overlay's frame in AppKit points. Tauri's physical positions are
/// converted with the scale of the display the window is on *now*, so moving
/// between a Retina and a non-Retina display through them lands the window in
/// the wrong place, usually back on the display it came from.
void samlu_set_overlay_frame(
  void *windowPointer,
  double x,
  double y,
  double width,
  double height,
  bool present
) {
  if (windowPointer == NULL) {
    return;
  }
  dispatch_async(dispatch_get_main_queue(), ^{
    NSWindow *window = (__bridge NSWindow *)windowPointer;
    if (present) {
      // Ordering out first lets a window that last showed on another Space
      // arrive on the one you are looking at now.
      [window orderOut:nil];
      samlu_apply_overlay_behavior(window);
    }
    NSRect content = NSMakeRect(x, y, width, height);
    [window setFrame:[window frameRectForContentRect:content] display:YES animate:NO];
    if (present) {
      [window orderFrontRegardless];
    }
  });
}

/// Hangs an overlay from the top centre of the active display, keeping its
/// current size. Used by the Samlu Island. While another app owns the camera
/// housing the overlay sits just below that app instead of over it.
void samlu_center_overlay_at_top(void *windowPointer) {
  if (windowPointer == NULL) {
    return;
  }
  dispatch_async(dispatch_get_main_queue(), ^{
    NSWindow *window = (__bridge NSWindow *)windowPointer;
    NSScreen *screen = samlu_active_screen();
    if (screen == nil) {
      return;
    }
    NSRect frame = window.frame;
    NSRect bounds = screen.frame;
    frame.origin.x = NSMidX(bounds) - NSWidth(frame) / 2.0;
    double depth = samlu_notch_neighbor_depth(screen);
    CGFloat top = NSMaxY(bounds) - (depth > 0.0 ? depth + 2.0 : 0.0);
    frame.origin.y = top - NSHeight(frame);
    [window setFrame:frame display:YES animate:NO];
  });
}

void samlu_pick_color(SamluColorCallback callback) {
  dispatch_async(dispatch_get_main_queue(), ^{
    samluSampler = [[NSColorSampler alloc] init];
    [samluSampler showSamplerWithSelectionHandler:^(NSColor *selectedColor) {
      if (selectedColor == nil) {
        callback(NULL);
        samluSampler = nil;
        return;
      }

      NSColor *rgb = [selectedColor colorUsingColorSpace:[NSColorSpace sRGBColorSpace]];
      if (rgb == nil) {
        callback(NULL);
        samluSampler = nil;
        return;
      }

      char hex[8];
      snprintf(
        hex,
        sizeof(hex),
        "#%02X%02X%02X",
        (int)lround(rgb.redComponent * 255.0),
        (int)lround(rgb.greenComponent * 255.0),
        (int)lround(rgb.blueComponent * 255.0)
      );
      callback(hex);
      samluSampler = nil;
    }];
  });
}

/// Whether the display under the pointer actually has a camera housing. The
/// Island hangs its bridge graphic off a real notch; on an external monitor
/// that graphic would just be an unexplained black tab, so it is not drawn.
/// Nor is it while another app owns the housing and the Island floats below.
bool samlu_active_display_has_notch(void) {
  __block BOOL notched = NO;
  void (^probe)(void) = ^{
    NSScreen *screen = samlu_active_screen();
    if (screen == nil) {
      return;
    }
    if (@available(macOS 12.0, *)) {
      notched = screen.safeAreaInsets.top > 0.0 && samlu_notch_neighbor_depth(screen) <= 0.0;
    }
  };
  if ([NSThread isMainThread]) {
    probe();
  } else {
    dispatch_sync(dispatch_get_main_queue(), probe);
  }
  return notched == YES;
}

void samlu_configure_overlay_window(void *windowPointer) {
  if (windowPointer == NULL) {
    return;
  }
  dispatch_async(dispatch_get_main_queue(), ^{
    NSWindow *window = (__bridge NSWindow *)windowPointer;
    samlu_apply_overlay_behavior(window);
  });
}

/// Marks an overlay to stay above the other overlays, launcher included. The
/// mark is remembered because every presentation re-applies the overlay
/// behavior, which would otherwise drop the window back to the shared level.
void samlu_raise_overlay_window(void *windowPointer) {
  if (windowPointer == NULL) {
    return;
  }
  dispatch_async(dispatch_get_main_queue(), ^{
    NSWindow *window = (__bridge NSWindow *)windowPointer;
    objc_setAssociatedObject(window, samluRaisedKey, @YES, OBJC_ASSOCIATION_RETAIN_NONATOMIC);
    samlu_apply_overlay_behavior(window);
  });
}

/// Shows a keyboard-driven overlay on the active display and makes it key
/// without activating Samlu, as Spotlight does. The app you were in stays
/// frontmost, and activating Samlu would switch to the Space where Settings
/// was last open.
void samlu_present_focusable_overlay_at_cursor(
  void *windowPointer,
  double width,
  double height,
  double topFraction
) {
  if (windowPointer == NULL) {
    return;
  }
  dispatch_async(dispatch_get_main_queue(), ^{
    NSWindow *window = (__bridge NSWindow *)windowPointer;
    [window orderOut:nil];
    samlu_apply_overlay_behavior(window);
    NSScreen *targetScreen = samlu_active_screen();

    [window setContentSize:NSMakeSize(width, height)];
    if (targetScreen != nil) {
      NSRect frame = targetScreen.frame;
      NSPoint origin = NSMakePoint(
        NSMidX(frame) - width / 2.0,
        NSMaxY(frame) - height - NSHeight(frame) * topFraction
      );
      [window setFrameOrigin:origin];
    }
    [window makeKeyAndOrderFront:nil];
  });
}

/// Gives a visible overlay keyboard focus again without activating Samlu.
void samlu_make_overlay_key(void *windowPointer) {
  if (windowPointer == NULL) {
    return;
  }
  dispatch_async(dispatch_get_main_queue(), ^{
    NSWindow *window = (__bridge NSWindow *)windowPointer;
    [window makeKeyAndOrderFront:nil];
  });
}

/// Grows or shrinks an overlay downward, holding its top edge still. Runs
/// inline when called on the main thread (Tauri runs synchronous commands
/// there), so the caller knows the window has its new size on return — the
/// launcher grows its window before its panel and relies on that order.
void samlu_resize_overlay_keeping_top(void *windowPointer, double height) {
  if (windowPointer == NULL) {
    return;
  }
  void (^resize)(void) = ^{
    NSWindow *window = (__bridge NSWindow *)windowPointer;
    NSRect frame = window.frame;
    NSRect content = [window contentRectForFrameRect:frame];
    CGFloat chrome = NSHeight(frame) - NSHeight(content);
    CGFloat target = height + chrome;
    if (fabs(target - NSHeight(frame)) < 0.5) {
      return;
    }
    CGFloat top = NSMaxY(frame);
    frame.origin.y = top - target;
    frame.size.height = target;
    [window setFrame:frame display:YES animate:NO];
  };
  if ([NSThread isMainThread]) {
    resize();
  } else {
    dispatch_async(dispatch_get_main_queue(), resize);
  }
}

/// Makes an overlay key without activating Samlu, as the launcher does.
/// Activating switched to the Space where Settings was last open, which
/// pulled the voice editor off a full screen app. Inserting hides the editor
/// first, which is what hands keyboard focus back before ⌘V.
void samlu_focus_overlay(void *windowPointer) {
  if (windowPointer == NULL) {
    return;
  }
  dispatch_async(dispatch_get_main_queue(), ^{
    NSWindow *window = (__bridge NSWindow *)windowPointer;
    [window orderOut:nil];
    samlu_apply_overlay_behavior(window);
    [window makeKeyAndOrderFront:nil];
  });
}

/// Waits, up to `timeoutMs`, for Samlu to have no key window, which is when
/// the keyboard belongs to the frontmost app again. Called off the main
/// thread; each probe hops to it.
bool samlu_wait_no_key_window(int timeoutMs) {
  int waited = 0;
  while (true) {
    __block BOOL none = NO;
    void (^probe)(void) = ^{
      none = [NSApp keyWindow] == nil;
    };
    if ([NSThread isMainThread]) {
      probe();
    } else {
      dispatch_sync(dispatch_get_main_queue(), probe);
    }
    if (none) {
      return true;
    }
    if (waited >= timeoutMs) {
      return false;
    }
    usleep(20000);
    waited += 20;
  }
}

/// Lets clicks fall through to whatever is behind the overlay, so a surface
/// that only reports status never steals a click.
void samlu_set_ignores_mouse_events(void *windowPointer, bool ignores) {
  if (windowPointer == NULL) {
    return;
  }
  dispatch_async(dispatch_get_main_queue(), ^{
    NSWindow *window = (__bridge NSWindow *)windowPointer;
    window.ignoresMouseEvents = ignores;
  });
}

void samlu_order_front_without_activating(void *windowPointer) {
  if (windowPointer == NULL) {
    return;
  }
  dispatch_async(dispatch_get_main_queue(), ^{
    NSWindow *window = (__bridge NSWindow *)windowPointer;
    [window orderOut:nil];
    samlu_apply_overlay_behavior(window);
    [window orderFrontRegardless];
  });
}

void samlu_set_background_mode(bool backgroundMode) {
  dispatch_async(dispatch_get_main_queue(), ^{
    [NSApp setActivationPolicy:
      backgroundMode
        ? NSApplicationActivationPolicyAccessory
        : NSApplicationActivationPolicyRegular
    ];
    if (!backgroundMode) {
      [NSApp activateIgnoringOtherApps:YES];
    }
  });
}

static void samlu_activate_with_window(NSWindow *window) {
  [NSApp activateIgnoringOtherApps:YES];
  [window deminiaturize:nil];
  [window makeKeyAndOrderFront:nil];
}

static BOOL samluMenuBarHandoverPending;

/// The menu bar only changes owner when an app activates. Reopening Samlu from
/// Finder, Spotlight or `open` activates it while it is still an accessory
/// app (LaunchServices activates before the reopen event arrives), so turning
/// regular afterwards leaves the previous app's menus up. Handing activation
/// to that app and taking it back gives Samlu the menu bar. Settings is shown
/// once Samlu is back, so the round trip never puts the other app's windows
/// over it.
static void samlu_present_after_menu_bar_handover(
  NSWindow *window,
  NSRunningApplication *menuBarOwner
) {
  samluMenuBarHandoverPending = YES;
  __block id observer = nil;
  void (^finish)(BOOL) = ^(BOOL timedOut) {
    if (observer == nil) {
      return;
    }
    [NSNotificationCenter.defaultCenter removeObserver:observer];
    observer = nil;
    samluMenuBarHandoverPending = NO;
    if (timedOut) {
      NSLog(@"Samlu: %@ did not take activation; showing Settings anyway",
        menuBarOwner.localizedName);
    }
    samlu_activate_with_window(window);
  };
  observer = [NSNotificationCenter.defaultCenter
    addObserverForName:NSApplicationDidResignActiveNotification
                object:NSApp
                 queue:nil
            usingBlock:^(NSNotification *notification) {
              (void)notification;
              finish(NO);
            }];
  if (@available(macOS 14.0, *)) {
    [NSApp yieldActivationToApplication:menuBarOwner];
  }
  if (![menuBarOwner activateWithOptions:0]) {
    finish(NO);
    return;
  }
  dispatch_after(
    dispatch_time(DISPATCH_TIME_NOW, (int64_t)(300 * NSEC_PER_MSEC)),
    dispatch_get_main_queue(),
    ^{
      finish(YES);
    }
  );
}

/// Brings the regular Settings window forward as one AppKit transaction. The
/// old sequence changed activation policy asynchronously and immediately asked
/// Tauri to show/focus, which could leave Samlu active but invisible.
bool samlu_present_application_window(void *windowPointer) {
  if (windowPointer == NULL) {
    return false;
  }
  dispatch_async(dispatch_get_main_queue(), ^{
    NSWindow *window = (__bridge NSWindow *)windowPointer;
    if (samluMenuBarHandoverPending) {
      return;
    }
    [NSApp setActivationPolicy:NSApplicationActivationPolicyRegular];
    NSRunningApplication *menuBarOwner =
      NSWorkspace.sharedWorkspace.menuBarOwningApplication;
    if (
      NSApp.isActive &&
      menuBarOwner != nil &&
      ![menuBarOwner isEqual:NSRunningApplication.currentApplication]
    ) {
      samlu_present_after_menu_bar_handover(window, menuBarOwner);
      return;
    }
    samlu_activate_with_window(window);
  });
  return true;
}
