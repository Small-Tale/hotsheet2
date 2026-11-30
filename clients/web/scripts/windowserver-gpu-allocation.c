// HS2-93325Y. Emit the allocation byte count from the observed AGX driver layout.
#include <CoreFoundation/CoreFoundation.h>
#include <IOKit/IOKitLib.h>
#include <inttypes.h>
#include <stdbool.h>
#include <stdio.h>

int main(void) {
    CFMutableDictionaryRef matching = IOServiceMatching("AGXAccelerator");
    if (!matching) {
        return 1;
    }

    io_iterator_t matches = IO_OBJECT_NULL;
    if (IOServiceGetMatchingServices(kIOMainPortDefault, matching, &matches) !=
        KERN_SUCCESS) {
        return 1;
    }
    io_service_t accelerator = IOIteratorNext(matches);
    io_service_t extra = IOIteratorNext(matches);
    bool unique = accelerator && !extra && IOIteratorIsValid(matches);
    IOObjectRelease(matches);
    if (extra) {
        IOObjectRelease(extra);
    }
    if (!unique) {
        if (accelerator) {
            IOObjectRelease(accelerator);
        }
        return 1;
    }

    CFTypeRef statistics = IORegistryEntryCreateCFProperty(
        accelerator, CFSTR("PerformanceStatistics"), kCFAllocatorDefault, 0);
    IOObjectRelease(accelerator);
    if (!statistics) {
        return 1;
    }

    int64_t bytes = 0;
    bool valid = false;
    if (CFGetTypeID(statistics) == CFDictionaryGetTypeID()) {
        CFTypeRef value = CFDictionaryGetValue(statistics, CFSTR("Alloc system memory"));
        valid = value && CFGetTypeID(value) == CFNumberGetTypeID() &&
                !CFNumberIsFloatType(value) &&
                CFNumberGetValue(value, kCFNumberSInt64Type, &bytes) && bytes >= 0;
    }
    CFRelease(statistics);
    if (!valid) {
        return 1;
    }
    printf("%" PRId64 "\n", bytes);
    return 0;
}
