// 例外と割り込みを、登録された処理へ配る。

#include "kernel.h"

#define COUNTERS 4
#define INTERRUPTS 11

// SR の、割り込みを受け付けるビット。例外の処理の中では、戻ったあとの設定のほうにある。
#define SR_INTERRUPTS (1 << 10 | 1 << 2)

enum { SYSCALL_NONE, SYSCALL_ENTER_CRITICAL, SYSCALL_EXIT_CRITICAL, SYSCALL_CHANGE_THREAD };
enum { EXCEPTION_INTERRUPT = 0, EXCEPTION_SYSCALL = 8 };

#define EVENT_EXCEPTION 0xF0000010
#define EVENT_COUNTER 0xF2000000
#define SPEC_INTERRUPTED 0x0002
#define SPEC_GENERAL 0x1000
#define SPEC_SYSCALL 0x4000

// 本体では、タイマー1と2が同じ番号を使い、通信と拡張端子が入れかわっている。
static const u8 interrupt_events[INTERRUPTS] = {1, 2, 3, 4, 5, 6, 6, 8, 11, 9, 10};

extern char exception_stack_top[];

// 全部の処理が終わったあとに戻す、レジスタの置き場。
static const struct State *exit_state;
static struct State default_exit;

// 処理したあとで、要求を消して、すぐに戻るか。
static u32 clears_counter[COUNTERS];
static u32 clears_interrupt[INTERRUPTS];

int is_requested(u32 bits) {
    return (INTERRUPT_REQUEST & INTERRUPT_ENABLED & bits) != 0;
}

void __attribute__((noreturn)) handle_exception(void) {
    for (int priority = 0; priority < PRIORITIES; priority++) {
        struct Handler *handler = CHAINS[priority].first;
        while (handler) {
            u32 result = handler->check ? handler->check() : 0;
            if (result && handler->handle)
                handler->handle(result);
            handler = handler->next;
        }
    }
    restore_state(exit_state, 1);
}

// C(02)
u32 enqueue_handler(u32 priority, struct Handler *handler) {
    // 同じものを2回つなぐと、輪になって終わらない。
    dequeue_handler(priority, handler);
    handler->next = CHAINS[priority].first;
    CHAINS[priority].first = handler;
    return 0;
}

// C(03)
struct Handler *dequeue_handler(u32 priority, struct Handler *handler) {
    struct Handler **place = &CHAINS[priority].first;
    while (*place) {
        if (*place == handler) {
            *place = handler->next;
            return handler;
        }
        place = &(*place)->next;
    }
    return 0;
}

static u32 check_syscall(void) {
    struct Thread *thread = PROCESS->thread;
    u32 code = thread->cause >> 2 & 31;
    if (code == EXCEPTION_INTERRUPT)
        return 0;
    if (code != EXCEPTION_SYSCALL) {
        deliver_event(EVENT_EXCEPTION, SPEC_GENERAL);
        // 行き先の無い例外。A(40h) を、自分の処理に差しかえるプログラムがある。
        ((void (*)(void))((u32 *)0x80000200)[0x40])();
        return_from_exception();
    }
    thread->epc += 4;
    switch (thread->r[4]) {
    case SYSCALL_NONE:
        break;
    case SYSCALL_ENTER_CRITICAL:
        thread->r[2] = (thread->sr & SR_INTERRUPTS) == SR_INTERRUPTS;
        thread->sr &= ~SR_INTERRUPTS;
        break;
    case SYSCALL_EXIT_CRITICAL:
        thread->sr |= SR_INTERRUPTS;
        break;
    case SYSCALL_CHANGE_THREAD:
        thread->r[2] = 1;
        PROCESS->thread = (struct Thread *)thread->r[5];
        break;
    default:
        deliver_event(EVENT_EXCEPTION, SPEC_SYSCALL);
    }
    return_from_exception();
}

static u32 check_counter(u32 counter, u32 bit) {
    if (!is_requested(bit))
        return 0;
    deliver_event(EVENT_COUNTER + counter, SPEC_INTERRUPTED);
    if (clears_counter[counter]) {
        INTERRUPT_REQUEST = ~bit;
        return_from_exception();
    }
    return 0;
}

static u32 check_timer0(void) {
    return check_counter(0, INTERRUPT_TIMER0);
}

static u32 check_timer1(void) {
    return check_counter(1, INTERRUPT_TIMER0 << 1);
}

static u32 check_timer2(void) {
    return check_counter(2, INTERRUPT_TIMER0 << 2);
}

static u32 check_vblank(void) {
    return check_counter(VBLANK_COUNTER, INTERRUPT_VBLANK);
}

// 残った割り込みを、番号ごとのイベントとして知らせる。
static u32 check_default(void) {
    for (int number = 0; number < INTERRUPTS; number++) {
        u32 bit = 1 << number;
        if (!is_requested(bit))
            continue;
        deliver_event(0xF0000000 + interrupt_events[number], SPEC_GENERAL);
        if (clears_interrupt[number])
            INTERRUPT_REQUEST = ~bit;
    }
    return 0;
}

static struct Handler counter_handlers[COUNTERS];
static struct Handler syscall_handler;
static struct Handler default_handler;

u32 enqueue(u32 priority, struct Handler *handler, u32 (*check)(void)) {
    handler->handle = 0;
    handler->check = check;
    return enqueue_handler(priority, handler);
}

// C(00)
u32 enqueue_root_counters(u32 priority) {
    static u32 (*const checks[COUNTERS])(void) = {
        check_timer0,
        check_timer1,
        check_timer2,
        check_vblank,
    };
    for (int counter = 0; counter < COUNTERS; counter++) {
        clears_counter[counter] = 1;
        enqueue(priority, &counter_handlers[counter], checks[counter]);
    }
    return 0;
}

// C(01)
u32 enqueue_syscall(u32 priority) {
    return enqueue(priority, &syscall_handler, check_syscall);
}

// C(0C)
u32 enqueue_default_interrupt(u32 priority) {
    clear_memory(clears_interrupt, sizeof(clears_interrupt));
    return enqueue(priority, &default_handler, check_default);
}

// C(0A)
u32 set_counter_clear(u32 counter, u32 is_cleared) {
    u32 old = clears_counter[counter];
    clears_counter[counter] = is_cleared;
    return old;
}

// C(0D)
void set_interrupt_clear(u32 number, u32 is_cleared) {
    clears_interrupt[number] = is_cleared;
}

// B(18)
struct State *reset_exit(void) {
    default_exit.ra = return_from_exception;
    default_exit.sp = exception_stack_top - 4;
    exit_state = &default_exit;
    return &default_exit;
}

// B(19)
void hook_exit(const struct State *state) {
    exit_state = state;
}

// 決まった順に登録する。同じ優先順では、あとから登録したものが先に呼ばれる。
void init_interrupts(void) {
    reset_exit();
    enqueue_disc();
    enqueue_syscall(0);
    enqueue_default_interrupt(3);
    enqueue_root_counters(1);
}
