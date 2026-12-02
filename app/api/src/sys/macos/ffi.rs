//! Every Apple function and constant the macOS layer uses, as its C header
//! declares it, and nothing else. The compiler can't check these lines, so a
//! change here is compared with the header (ALL_md/MacOS.md §4).

#![allow(non_upper_case_globals, non_camel_case_types)]

use std::ffi::{c_char, c_int, c_ulong, c_void};

pub type CFTypeRef = *const c_void;
pub type CFStringRef = *const c_void;
pub type CFDataRef = *const c_void;
pub type CFDictionaryRef = *const c_void;
pub type CFRunLoopRef = *mut c_void;
pub type CFRunLoopSourceRef = *mut c_void;
pub type CFMachPortRef = *mut c_void;
pub type CFNotificationCenterRef = *mut c_void;
pub type CGEventRef = *mut c_void;
pub type CGEventSourceRef = *mut c_void;
pub type CGEventTapProxy = *mut c_void;
pub type TISInputSourceRef = *mut c_void;
pub type CFSetRef = *const c_void;
pub type CFNumberRef = *const c_void;
pub type CFMutableDictionaryRef = *mut c_void;
pub type IOHIDManagerRef = *mut c_void;
pub type IOHIDDeviceRef = *mut c_void;
/// A Mach port name.
pub type io_service_t = u32;
pub type CFTypeID = c_ulong;
pub type IOReturn = i32;
pub type CFIndex = isize;
pub type CFOptionFlags = c_ulong;
pub type CFTimeInterval = f64;
pub type Boolean = u8;
pub type UniCharCount = c_ulong;

pub type CGEventTapCallBack = extern "C" fn(CGEventTapProxy, u32, CGEventRef, *mut c_void) -> CGEventRef;
pub type CFNotificationCallback = extern "C" fn(CFNotificationCenterRef, *mut c_void, CFStringRef, *const c_void, CFDictionaryRef);
/// `None` takes a callback away again.
pub type IOHIDReportCallback = Option<extern "C" fn(*mut c_void, IOReturn, *mut c_void, u32, u32, *mut u8, CFIndex)>;
pub type IOHIDCallback = Option<extern "C" fn(*mut c_void, IOReturn, *mut c_void)>;

// CGEventTypes.h and IOLLEvent.h
pub const kCGSessionEventTap: u32 = 1;
pub const kCGHeadInsertEventTap: u32 = 0;
pub const kCGTailAppendEventTap: u32 = 1;
pub const kCGEventTapOptionDefault: u32 = 0;
pub const kCGEventKeyDown: u32 = 10;
pub const kCGEventKeyUp: u32 = 11;
pub const kCGEventTapDisabledByTimeout: u32 = 0xFFFF_FFFE;
pub const kCGEventTapDisabledByUserInput: u32 = 0xFFFF_FFFF;
pub const kCGKeyboardEventKeycode: u32 = 9;
pub const kCGEventSourceUnixProcessID: u32 = 41;
pub const kCGEventSourceUserData: u32 = 42;
pub const kCGEventSourceStateHIDSystemState: i32 = 1;

// CFString.h, CFRunLoop.h, CFNotificationCenter.h, CFUserNotification.h
pub const kCFStringEncodingUTF8: u32 = 0x0800_0100;
pub const kCFRunLoopRunFinished: i32 = 1;
pub const CFNotificationSuspensionBehaviorDeliverImmediately: CFIndex = 4;
pub const kCFUserNotificationNoteAlertLevel: CFOptionFlags = 1;
pub const kCFNumberSInt32Type: CFIndex = 3;

// IOHIDLib.h, IOHIDKeys.h
pub const kIOHIDRequestTypeListenEvent: u32 = 1;
pub const kIOHIDOptionsTypeNone: u32 = 0;

// UnicodeUtilities.h
pub const kUCKeyActionDown: u16 = 0;

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    pub fn CGEventTapCreate(
        tap: u32,
        place: u32,
        options: u32,
        events: u64,
        callback: CGEventTapCallBack,
        info: *mut c_void,
    ) -> CFMachPortRef;
    pub fn CGEventTapEnable(tap: CFMachPortRef, enable: bool);
    pub fn CGEventTapIsEnabled(tap: CFMachPortRef) -> bool;
    pub fn CGEventGetFlags(event: CGEventRef) -> u64;
    pub fn CGEventSetFlags(event: CGEventRef, flags: u64);
    pub fn CGEventGetIntegerValueField(event: CGEventRef, field: u32) -> i64;
    pub fn CGEventSetIntegerValueField(event: CGEventRef, field: u32, value: i64);
    pub fn CGEventSourceCreate(state: i32) -> CGEventSourceRef;
    pub fn CGEventSourceSetLocalEventsSuppressionInterval(source: CGEventSourceRef, seconds: CFTimeInterval);
    pub fn CGEventSourceKeyState(state: i32, key: u16) -> bool;
    pub fn CGEventCreateKeyboardEvent(source: CGEventSourceRef, key: u16, down: bool) -> CGEventRef;
    pub fn CGEventKeyboardSetUnicodeString(event: CGEventRef, length: UniCharCount, text: *const u16);
    pub fn CGEventPost(tap: u32, event: CGEventRef);
    pub fn CGPreflightPostEventAccess() -> bool;
    pub fn CGSessionCopyCurrentDictionary() -> CFDictionaryRef;
}

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    pub static kAXTrustedCheckOptionPrompt: CFStringRef;
    pub fn AXIsProcessTrustedWithOptions(options: CFDictionaryRef) -> Boolean;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    pub static kCFRunLoopCommonModes: CFStringRef;
    pub static kCFRunLoopDefaultMode: CFStringRef;
    pub static kCFBooleanTrue: CFTypeRef;
    // Structs. Only their addresses are used.
    pub static kCFTypeDictionaryKeyCallBacks: [u8; 0];
    pub static kCFTypeDictionaryValueCallBacks: [u8; 0];

    pub fn CFRelease(value: CFTypeRef);
    pub fn CFMachPortCreateRunLoopSource(allocator: CFTypeRef, port: CFMachPortRef, order: CFIndex) -> CFRunLoopSourceRef;
    pub fn CFMachPortInvalidate(port: CFMachPortRef);
    pub fn CFRunLoopGetCurrent() -> CFRunLoopRef;
    pub fn CFRunLoopAddSource(run_loop: CFRunLoopRef, source: CFRunLoopSourceRef, mode: CFStringRef);
    pub fn CFRunLoopRunInMode(mode: CFStringRef, seconds: CFTimeInterval, return_after_one: Boolean) -> i32;
    pub fn CFDataGetBytePtr(data: CFDataRef) -> *const u8;
    pub fn CFDictionaryCreate(
        allocator: CFTypeRef,
        keys: *const *const c_void,
        values: *const *const c_void,
        count: CFIndex,
        key_calls: *const c_void,
        value_calls: *const c_void,
    ) -> CFDictionaryRef;
    pub fn CFStringCreateWithBytes(
        allocator: CFTypeRef,
        bytes: *const u8,
        length: CFIndex,
        encoding: u32,
        external: Boolean,
    ) -> CFStringRef;
    pub fn CFGetTypeID(value: CFTypeRef) -> CFTypeID;
    pub fn CFNumberGetTypeID() -> CFTypeID;
    pub fn CFStringGetTypeID() -> CFTypeID;
    pub fn CFNumberCreate(allocator: CFTypeRef, kind: CFIndex, value: *const c_void) -> CFNumberRef;
    pub fn CFNumberGetValue(number: CFNumberRef, kind: CFIndex, value: *mut c_void) -> Boolean;
    pub fn CFStringGetCString(string: CFStringRef, buffer: *mut c_char, size: CFIndex, encoding: u32) -> Boolean;
    pub fn CFSetGetCount(set: CFSetRef) -> CFIndex;
    pub fn CFSetGetValues(set: CFSetRef, values: *mut *const c_void);
    pub fn CFNotificationCenterGetDistributedCenter() -> CFNotificationCenterRef;
    pub fn CFNotificationCenterAddObserver(
        center: CFNotificationCenterRef,
        observer: *const c_void,
        callback: CFNotificationCallback,
        name: CFStringRef,
        object: *const c_void,
        suspension: CFIndex,
    );
    pub fn CFUserNotificationDisplayAlert(
        timeout: CFTimeInterval,
        flags: CFOptionFlags,
        icon: CFTypeRef,
        sound: CFTypeRef,
        localization: CFTypeRef,
        header: CFStringRef,
        message: CFStringRef,
        default_button: CFStringRef,
        other_button: CFStringRef,
        third_button: CFStringRef,
        response: *mut CFOptionFlags,
    ) -> i32;
}

#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    pub static kTISPropertyUnicodeKeyLayoutData: CFStringRef;
    pub static kTISNotifySelectedKeyboardInputSourceChanged: CFStringRef;
    // Main thread only.
    pub fn TISCopyCurrentKeyboardInputSource() -> TISInputSourceRef;
    pub fn TISCopyCurrentKeyboardLayoutInputSource() -> TISInputSourceRef;
    pub fn TISCopyCurrentASCIICapableKeyboardLayoutInputSource() -> TISInputSourceRef;
    pub fn TISGetInputSourceProperty(source: TISInputSourceRef, key: CFStringRef) -> *mut c_void;
    pub fn LMGetKbdType() -> u8;
    pub fn IsSecureEventInputEnabled() -> Boolean;
}

#[link(name = "CoreServices", kind = "framework")]
unsafe extern "C" {
    pub fn UCKeyTranslate(
        layout: *const c_void,
        key: u16,
        action: u16,
        modifiers: u32,
        keyboard_type: u32,
        options: u32,
        dead_keys: *mut u32,
        room: UniCharCount,
        length: *mut UniCharCount,
        text: *mut u16,
    ) -> i32;
}

#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    pub fn IOHIDManagerCreate(allocator: CFTypeRef, options: u32) -> IOHIDManagerRef;
    pub fn IOHIDManagerSetDeviceMatching(manager: IOHIDManagerRef, matching: CFDictionaryRef);
    pub fn IOHIDManagerCopyDevices(manager: IOHIDManagerRef) -> CFSetRef;
    pub fn IOHIDDeviceGetService(device: IOHIDDeviceRef) -> io_service_t;
    pub fn IOHIDDeviceGetProperty(device: IOHIDDeviceRef, key: CFStringRef) -> CFTypeRef;
    pub fn IOHIDDeviceCreate(allocator: CFTypeRef, service: io_service_t) -> IOHIDDeviceRef;
    pub fn IOHIDDeviceOpen(device: IOHIDDeviceRef, options: u32) -> IOReturn;
    pub fn IOHIDDeviceClose(device: IOHIDDeviceRef, options: u32) -> IOReturn;
    pub fn IOHIDDeviceScheduleWithRunLoop(device: IOHIDDeviceRef, run_loop: CFRunLoopRef, mode: CFStringRef);
    pub fn IOHIDDeviceUnscheduleFromRunLoop(device: IOHIDDeviceRef, run_loop: CFRunLoopRef, mode: CFStringRef);
    pub fn IOHIDDeviceRegisterInputReportCallback(
        device: IOHIDDeviceRef,
        report: *mut u8,
        length: CFIndex,
        callback: IOHIDReportCallback,
        context: *mut c_void,
    );
    pub fn IOHIDDeviceRegisterRemovalCallback(device: IOHIDDeviceRef, callback: IOHIDCallback, context: *mut c_void);
    pub fn IOHIDRequestAccess(request: u32) -> bool;
    pub fn IORegistryEntryGetRegistryEntryID(entry: io_service_t, id: *mut u64) -> i32;
    /// Its dictionary is for `IOServiceGetMatchingService`, which consumes it.
    pub fn IORegistryEntryIDMatching(id: u64) -> CFMutableDictionaryRef;
    pub fn IOServiceGetMatchingService(main_port: u32, matching: CFDictionaryRef) -> io_service_t;
    pub fn IOObjectRelease(object: io_service_t) -> i32;
}

#[link(name = "objc")]
unsafe extern "C" {
    pub fn objc_autoreleasePoolPush() -> *mut c_void;
    pub fn objc_autoreleasePoolPop(pool: *mut c_void);
}

// libSystem, which is always linked.
unsafe extern "C" {
    pub fn pthread_main_np() -> c_int;
}
