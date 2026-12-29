// コントローラー。V-Blank のたびに読み、ゲームが決めた場所に置く。

#include "kernel.h"

#define PORTS 2
#define PRIORITY 2
// 1バイトごとに呼ばれるので、タイマーより先に調べて、ゲームの時間を減らさない。
#define CARD_PRIORITY 1
#define BUFFER_SIZE 0x22

// コントローラーを呼ぶ番号と、読む命令。
#define ADDRESS 0x01
#define COMMAND_READ 0x42
#define READY 0x5A

enum { PAD_OK = 0x00, PAD_FAILED = 0xFF };

static u8 *buffers[PORTS];
// コントローラーへ送る値。振動に使う。
static const u8 *outputs[PORTS];
static u32 is_enabled;
static u32 clears_vblank;

static u8 simple_buffers[PORTS][BUFFER_SIZE];
static u32 *simple_target;

static struct Handler pad_handler;
static struct Handler card_handler;

static u32 receive_pad(u32 port, u8 *buffer) {
    const u8 *output = outputs[port];
    if (exchange_more(ADDRESS) < 0)
        return PAD_FAILED;
    int id = exchange_more(COMMAND_READ);
    if (id < 0 || exchange_more(0) != READY)
        return PAD_FAILED;
    buffer[1] = id;
    // 下の4ビットは、続く値の数（16ビット単位）。0は16を表す。
    int size = 2 * (id & 0xF ? id & 0xF : 16);
    for (int index = 0; index < size; index++) {
        u32 value = output && index < 2 ? output[index] : 0;
        int received = index < size - 1 ? exchange_more(value) : (int)exchange(value);
        if (received < 0)
            return PAD_FAILED;
        buffer[2 + index] = received;
    }
    return PAD_OK;
}

static void read_pad(u32 port) {
    u8 *buffer = buffers[port];
    if (!buffer)
        return;
    select_port(port);
    buffer[0] = receive_pad(port, buffer);
    release_port();
}

// 逆の順に並んだ、1台分のボタン。使えないものは、何も押していないことにする。
static u32 simple_buttons(const u8 *buffer) {
    enum { DIGITAL_PAD = 0x41, TWIST_PAD = 0x23 };
    u32 buttons = buffer[2] << 8 | buffer[3];
    if (buffer[0] == PAD_OK && buffer[1] == DIGITAL_PAD)
        return buttons;
    if (buffer[0] == PAD_OK && buffer[1] == TWIST_PAD) {
        buttons |= 0x07C7;
        if (buffer[5] > 0x10)
            buttons &= ~(1 << 6);
        if (buffer[6] > 0x10)
            buttons &= ~(1 << 7);
        return buttons;
    }
    return 0xFFFF;
}

// B(16)
u32 read_pads_simple(void) {
    u32 buttons = simple_buttons(simple_buffers[1]) << 16 | simple_buttons(simple_buffers[0]);
    if (simple_target)
        *simple_target = buttons;
    return buttons;
}

static void read_pads(void) {
    for (u32 port = 0; port < PORTS; port++)
        read_pad(port);
    if (simple_target)
        read_pads_simple();
}

static u32 check_card_answer(void) {
    if (!is_card_moving() || !is_requested(INTERRUPT_CONTROLLER))
        return 0;
    continue_card();
    // 1セクターで140回ほど呼ばれるので、ほかに何も無ければ、すぐに戻る。
    if (!is_requested(-1))
        return_from_exception();
    return 0;
}

static u32 check_port(void) {
    if (!is_requested(INTERRUPT_VBLANK))
        return 0;
    // カードが使っている間は、同じ線を使うコントローラーを読めない。
    if (is_enabled && !is_card_moving())
        read_pads();
    advance_cards();
    if (clears_vblank && pad_clear_code)
        INTERRUPT_REQUEST = ~INTERRUPT_VBLANK;
    return 0;
}

// B(12)
u32 init_pads(u8 *buffer1, u32 size1, u8 *buffer2, u32 size2) {
    buffers[0] = buffer1;
    buffers[1] = buffer2;
    clear_memory(buffer1, size1);
    clear_memory(buffer2, size2);
    outputs[0] = 0;
    outputs[1] = 0;
    simple_target = 0;
    is_enabled = 1;
    return 1;
}

// B(13)・B(4B)
u32 start_pads(void) {
    u32 was_enabled = enter_critical_section();
    enqueue(PRIORITY, &pad_handler, check_port);
    enqueue(CARD_PRIORITY, &card_handler, check_card_answer);
    clears_vblank = 1;
    // こちらで要求が消えると、コントローラーの番まで届かない。
    set_counter_clear(VBLANK_COUNTER, 0);
    INTERRUPT_REQUEST = ~INTERRUPT_VBLANK;
    INTERRUPT_ENABLED |= INTERRUPT_VBLANK;
    if (was_enabled)
        exit_critical_section();
    return 1;
}

// B(14)・B(4C)
void stop_pads(void) {
    u32 was_enabled = enter_critical_section();
    dequeue_handler(PRIORITY, &pad_handler);
    dequeue_handler(CARD_PRIORITY, &card_handler);
    leave_port();
    set_counter_clear(VBLANK_COUNTER, 1);
    if (was_enabled)
        exit_critical_section();
}

// B(15)
u32 init_pads_simple(u32 type, u32 *target) {
    if (type != 0x20000000 && type != 0x20000001)
        return 0;
    init_pads(simple_buffers[0], BUFFER_SIZE, simple_buffers[1], BUFFER_SIZE);
    simple_target = target;
    start_pads();
    return 2;
}

// B(5B)
u32 set_pad_clear(u32 is_cleared) {
    u32 old = clears_vblank;
    clears_vblank = is_cleared;
    return old;
}

// 番号の無い機能。B(5Bh) からのずれで呼ばれる。
void set_pad_output(const u8 *output1, u32 size1, const u8 *output2, u32 size2) {
    (void)size1;
    (void)size2;
    outputs[0] = output1;
    outputs[1] = output2;
}

void set_pads_enabled(u32 enabled) {
    is_enabled = enabled;
}

void enable_pads(void) {
    set_pads_enabled(1);
}

void disable_pads(void) {
    set_pads_enabled(0);
}
