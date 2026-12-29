// 画像の部品へ送る機能。

#include "kernel.h"

#define VIDEO_COMMAND IO32(0x1810)
#define VIDEO_STATUS IO32(0x1814)
#define VIDEO_CONTROL IO32(0x1814)

#define STATUS_READY_FOR_COMMAND (1 << 26)
#define STATUS_READY_FOR_BLOCK (1 << 28)
#define STATUS_DMA (3 << 29)

#define DMA_OFF 0x04000000
#define DMA_TO_VIDEO 0x04000002
#define COPY_TO_VRAM 0xA0000000

#define TIMEOUT 0x1000000

// `address` のビットが `value` になるまで待つ。間に合わなければ0。
static int wait_for(volatile u32 *address, u32 bits, u32 value) {
    for (u32 left = TIMEOUT; left; left--)
        if ((*address & bits) == value)
            return 1;
    return 0;
}

// A(4E)
u32 wait_for_video(void) {
    int is_done = 1;
    if (VIDEO_STATUS & STATUS_DMA) {
        is_done = wait_for(&DMA_CONTROL(DMA_VIDEO), DMA_IS_ACTIVE, 0);
        is_done &= wait_for(&VIDEO_STATUS, STATUS_READY_FOR_BLOCK, STATUS_READY_FOR_BLOCK);
        VIDEO_CONTROL = DMA_OFF;
    } else {
        is_done = wait_for(&VIDEO_STATUS, STATUS_READY_FOR_BLOCK, STATUS_READY_FOR_BLOCK);
    }
    return is_done ? 0 : -1;
}

// A(48)
void send_video_control(u32 command) {
    VIDEO_CONTROL = command;
}

// A(49)
u32 send_video_command(u32 command) {
    u32 result = wait_for_video();
    VIDEO_COMMAND = command;
    return result;
}

// A(4A)
u32 send_video_commands(const u32 *source, u32 count) {
    wait_for_video();
    for (; count; count--)
        VIDEO_COMMAND = *source++;
    return 0;
}

static void start_dma(const u32 *source, u32 blocks, u32 control) {
    VIDEO_CONTROL = DMA_TO_VIDEO;
    DMA_ENABLED |= DMA_ENABLED_BIT(DMA_VIDEO);
    DMA_ADDRESS(DMA_VIDEO) = (u32)source;
    DMA_BLOCKS(DMA_VIDEO) = blocks;
    DMA_CONTROL(DMA_VIDEO) = control;
}

// A(4B)
void send_video_list(const u32 *source) {
    wait_for_video();
    DMA_INTERRUPT = 0;
    start_dma(source, 0, 0x01000401);
}

// A(4C)
u32 stop_video_dma(void) {
    DMA_CONTROL(DMA_VIDEO) = 0x401;
    VIDEO_CONTROL = DMA_OFF;
    VIDEO_CONTROL = 0x02000000;
    VIDEO_CONTROL = 0x01000000;
    return 0x1F801814;
}

// A(4D)
u32 get_video_status(void) {
    return VIDEO_STATUS;
}

static void start_picture(u32 x, u32 y, u32 width, u32 height) {
    VIDEO_COMMAND = COPY_TO_VRAM;
    VIDEO_COMMAND = y << 16 | (x & 0xFFFF);
    VIDEO_COMMAND = height << 16 | (width & 0xFFFF);
}

// A(46)
const u32 *send_picture(u32 x, u32 y, u32 width, u32 height, const u32 *source) {
    wait_for(&VIDEO_STATUS, STATUS_READY_FOR_COMMAND, STATUS_READY_FOR_COMMAND);
    start_picture(x, y, width, height);
    for (u32 left = width * height / 2; left; left--)
        VIDEO_COMMAND = *source++;
    return source;
}

// A(47)
u32 send_picture_by_dma(u32 x, u32 y, u32 width, u32 height, const u32 *source) {
    wait_for_video();
    start_picture(x, y, width, height);
    start_dma(source, (width * height / 32) << 16 | 0x10, 0x01000201);
    return 0x1F801810;
}
