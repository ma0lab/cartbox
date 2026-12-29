// コントローラーとメモリーカードの端子との、1バイトずつのやり取り。

#include "kernel.h"

#define SERIAL_DATA IO8(0x1040)
#define SERIAL_STATUS IO32(0x1044)
#define SERIAL_MODE IO16(0x1048)
#define SERIAL_CONTROL IO16(0x104A)
#define SERIAL_BAUD IO16(0x104E)

#define STATUS_RECEIVED (1 << 1)
#define STATUS_ANSWERED (1 << 7)

#define CONTROL_SEND (1 << 0)
#define CONTROL_SELECT (1 << 1)
#define CONTROL_CLEAR (1 << 4)
#define CONTROL_RESET (1 << 6)
#define CONTROL_ANSWER_INTERRUPT (1 << 12)
#define CONTROL_PORT(port) ((port) << 13)

// 返事を待つ回数。資料では100µs（3387クロック）まで待つ。1回は、約11クロック。
#define ANSWER_WAIT 310

static void wait(int count) {
    for (volatile int left = count; left > 0; left--)
        ;
}

void select_port(u32 port) {
    // ゲームが自分で通信したあとの、受け取った値や割り込みの印を消す。
    SERIAL_CONTROL = CONTROL_RESET;
    SERIAL_MODE = 0x0D;
    SERIAL_BAUD = 0x88;
    SERIAL_CONTROL = CONTROL_SELECT | CONTROL_PORT(port);
    wait(20);
    SERIAL_CONTROL =
        CONTROL_SEND | CONTROL_SELECT | CONTROL_ANSWER_INTERRUPT | CONTROL_PORT(port);
}

void release_port(void) {
    SERIAL_CONTROL = 0;
    wait(20);
}

// 送るだけで、返事を待たない。
void send_byte(u32 value) {
    SERIAL_DATA = value;
}

// 割り込みで返事を知ったときに、受け取った値を返す。
u32 receive_byte(void) {
    u32 received = SERIAL_DATA;
    // 返事の合図が終わるまで、要求を消せない。
    for (int left = 200; left > 0 && SERIAL_STATUS & STATUS_ANSWERED; left--)
        ;
    SERIAL_CONTROL |= CONTROL_CLEAR;
    INTERRUPT_REQUEST = ~INTERRUPT_CONTROLLER;
    return received;
}

// 1バイトを送って、届くまで待つ。受け取った値は、まだ読まない。
static void send_and_wait(u32 value) {
    INTERRUPT_REQUEST = ~INTERRUPT_CONTROLLER;
    send_byte(value);
    while (!(SERIAL_STATUS & STATUS_RECEIVED))
        ;
}

// 1バイトを送って、受け取った値を返す。
u32 exchange(u32 value) {
    send_and_wait(value);
    return SERIAL_DATA;
}

// 1バイトを送って、続きがあるという返事を待つ。返事が無ければ -1。
int exchange_more(u32 value) {
    send_and_wait(value);
    for (int left = ANSWER_WAIT; left > 0; left--)
        if (INTERRUPT_REQUEST & INTERRUPT_CONTROLLER)
            return receive_byte();
    return -1;
}
