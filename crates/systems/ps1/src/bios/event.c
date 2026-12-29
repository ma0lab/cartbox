// イベント・スレッド・タイマー。

#include "kernel.h"

#define ERROR 0xFFFFFFFF
#define EVENT_HANDLE 0xF1000000
#define THREAD_HANDLE 0xFF000000
#define INDEX(handle) ((handle) & 0xFFFF)

enum { EVENT_FREE = 0, EVENT_DISABLED = 0x1000, EVENT_BUSY = 0x2000, EVENT_READY = 0x4000 };
enum { MODE_CALL = 0x1000, MODE_MARK = 0x2000 };
enum { THREAD_FREE = 0x1000, THREAD_USED = 0x4000 };

#define TIMERS 3
#define TIMER_VALUE(timer) IO32(0x1100 + 0x10 * (timer))
#define TIMER_MODE(timer) IO32(0x1104 + 0x10 * (timer))
#define TIMER_TARGET(timer) IO32(0x1108 + 0x10 * (timer))

// B(07)
void deliver_event(u32 class, u32 spec) {
    struct Event *events = EVENTS;
    for (u32 index = 0; index < EVENT_COUNT; index++) {
        struct Event *event = &events[index];
        if (event->status != EVENT_BUSY || event->class != class || event->spec != spec)
            continue;
        if (event->mode == MODE_MARK)
            event->status = EVENT_READY;
        else if (event->mode == MODE_CALL && event->function)
            event->function();
    }
}

// B(20)
void undeliver_event(u32 class, u32 spec) {
    struct Event *events = EVENTS;
    for (u32 index = 0; index < EVENT_COUNT; index++) {
        struct Event *event = &events[index];
        if (event->status == EVENT_READY && event->mode == MODE_MARK && event->class == class &&
            event->spec == spec)
            event->status = EVENT_BUSY;
    }
}

// C(04)
u32 free_event_slot(void) {
    for (u32 index = 0; index < EVENT_COUNT; index++)
        if (EVENTS[index].status == EVENT_FREE)
            return index;
    return ERROR;
}

// B(08)
u32 open_event(u32 class, u32 spec, u32 mode, void (*function)(void)) {
    u32 index = free_event_slot();
    if (index == ERROR)
        return ERROR;
    struct Event *event = &EVENTS[index];
    event->class = class;
    event->status = EVENT_DISABLED;
    event->spec = spec;
    event->mode = mode;
    event->function = function;
    return EVENT_HANDLE | index;
}

// 開いているイベント。無い番号なら0。
static struct Event *find_event(u32 handle) {
    if (INDEX(handle) >= EVENT_COUNT)
        return 0;
    struct Event *event = &EVENTS[INDEX(handle)];
    return event->status == EVENT_FREE ? 0 : event;
}

static u32 set_event_status(u32 handle, u32 status) {
    struct Event *event = find_event(handle);
    if (event)
        event->status = status;
    return 1;
}

// B(09)
u32 close_event(u32 handle) {
    return set_event_status(handle, EVENT_FREE);
}

// B(0C)
u32 enable_event(u32 handle) {
    return set_event_status(handle, EVENT_BUSY);
}

// B(0D)
u32 disable_event(u32 handle) {
    return set_event_status(handle, EVENT_DISABLED);
}

// B(0B)
u32 test_event(u32 handle) {
    struct Event *event = find_event(handle);
    if (!event || event->status != EVENT_READY)
        return 0;
    event->status = EVENT_BUSY;
    return 1;
}

// B(0A)
u32 wait_event(u32 handle) {
    volatile struct Event *event = find_event(handle);
    if (!event)
        return 0;
    for (;;) {
        u32 status = event->status;
        if (status == EVENT_READY) {
            event->status = EVENT_BUSY;
            return 1;
        }
        if (status != EVENT_BUSY)
            return 0;
    }
}

// C(05)
u32 free_thread_slot(void) {
    for (u32 index = 0; index < THREAD_COUNT; index++)
        if (THREADS[index].status == THREAD_FREE)
            return index;
    return ERROR;
}

// B(0E)
u32 open_thread(u32 pc, u32 sp, u32 gp) {
    u32 index = free_thread_slot();
    if (index == ERROR)
        return ERROR;
    struct Thread *thread = &THREADS[index];
    thread->status = THREAD_USED;
    thread->unused = 0x1000;
    thread->epc = pc;
    thread->r[28] = gp;
    thread->r[29] = sp;
    thread->r[30] = sp;
    return THREAD_HANDLE | index;
}

// B(0F)
u32 close_thread(u32 handle) {
    THREADS[INDEX(handle)].status = THREAD_FREE;
    return 1;
}

// B(10)
u32 change_to_thread(u32 handle) {
    // 戻り値の1は、止まるスレッドのレジスタに入り、戻ってきたときに受け取る。
    switch_thread(&THREADS[INDEX(handle)]);
    return 1;
}

// 1つ目のスレッドを、いま動いているものにする。
void init_threads(void) {
    for (u32 index = 0; index < THREAD_COUNT; index++)
        THREADS[index].status = THREAD_FREE;
    THREADS[0].status = THREAD_USED;
    PROCESS->thread = &THREADS[0];
}

// B(02)
u32 init_timer(u32 timer, u32 target, u32 flags) {
    if (timer >= TIMERS)
        return 0;
    TIMER_MODE(timer) = 0;
    TIMER_TARGET(timer) = target & 0xFFFF;
    u32 mode = flags & 1 << 4 ? 0x49 : 0x48;
    if (!(flags & 1))
        mode |= 0x100;
    if (flags & 1 << 12)
        mode |= 0x10;
    TIMER_MODE(timer) = mode;
    return 1;
}

// B(03)
u32 get_timer(u32 timer) {
    return timer < TIMERS ? TIMER_VALUE(timer) & 0xFFFF : 0;
}

static u32 timer_interrupt(u32 timer) {
    return timer < TIMERS ? INTERRUPT_TIMER0 << timer : INTERRUPT_VBLANK;
}

// B(04)
u32 enable_timer_interrupt(u32 timer) {
    INTERRUPT_ENABLED |= timer_interrupt(timer);
    return timer < TIMERS;
}

// B(05)
u32 disable_timer_interrupt(u32 timer) {
    INTERRUPT_ENABLED &= ~timer_interrupt(timer);
    return 1;
}

// B(06)
u32 restart_timer(u32 timer) {
    if (timer >= TIMERS)
        return 0;
    TIMER_VALUE(timer) = 0;
    return 1;
}
