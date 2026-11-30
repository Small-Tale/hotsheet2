// HS2-HTSFNF. Emit only numeric CoreGraphics display counts for the incident recorder.
#include <CoreGraphics/CoreGraphics.h>
#include <stdint.h>
#include <stdio.h>

int main(void) {
    enum { display_limit = 32 };
    CGDirectDisplayID displays[display_limit];
    uint32_t online = 0;
    if (CGGetOnlineDisplayList(display_limit, displays, &online) != kCGErrorSuccess ||
        online == display_limit) {
        return 1;
    }

    uint32_t asleep = 0;
    for (uint32_t index = 0; index < online; ++index) {
        if (CGDisplayIsAsleep(displays[index])) {
            ++asleep;
        }
    }

    printf("{\"online\":%u,\"asleep\":%u}\n", online, asleep);
    return 0;
}
