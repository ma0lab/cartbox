// 起動と、そのほかの機能。

#include "kernel.h"

#define KERNEL_HEAP ((u32 *)0xA000E000)
#define KERNEL_HEAP_SIZE 0x2000
#define MEGABYTES (*(volatile u32 *)0x80000060)
#define MEMORY_CONTROL IO32(0x1060)

// 文字の絵の場所。
#define SYMBOLS 0xBFC66000
#define KANJI 0xBFC69D68
#define GLYPH_SIZE 30
#define ROW_CELLS 94

extern const u32 kernel_date;
extern const char kernel_version[];

// ゲームは、この並びを当てにして、直接書き換えることがある。
struct Configuration configuration;

static u32 random_value;

void init_threads(void);

u32 return_zero(void) {
    return 0;
}

u32 return_error(void) {
    return -1;
}

// A(45)
void install_call_vectors(void) {
    memcpy((void *)0x800000A0, call_vectors, sizeof(call_vectors));
}

// C(07)
void install_exception_vector(void) {
    memcpy((void *)0x80000080, exception_vector, sizeof(exception_vector));
    // 0番地を memcpy に渡すと、写されない。
    u32 *start = (u32 *)0x80000000;
    memcpy(start, exception_vector, sizeof(exception_vector));
    // 本体では、ディスクを待つ間に、ここが3になる。
    start[0] = 3;
    flush_cache();
}

static void set_table(u32 index, u32 size) {
    TABLES[index].address = allocate_kernel_memory(size);
    TABLES[index].size = size;
    clear_memory(TABLES[index].address, size);
}

static void set_up_kernel(u32 events, u32 threads, u32 stack) {
    configuration.events = events;
    configuration.threads = threads;
    configuration.stack = stack;
    init_kernel_memory(KERNEL_HEAP, KERNEL_HEAP_SIZE);
    set_table(0, PRIORITIES * sizeof(struct Chain));
    set_table(1, sizeof(struct Process));
    set_table(2, threads * sizeof(struct Thread));
    set_table(4, events * sizeof(struct Event));
    init_threads();
    init_interrupts();
}

// 全部の表が、割り当て用のメモリに入るか。割り当ての1つずつに、先頭の1語が付く。
static int fits_kernel_memory(u32 events, u32 threads) {
    // 先に1つずつ調べて、下の掛け算があふれないようにする。
    if (events > KERNEL_HEAP_SIZE / sizeof(struct Event) ||
        threads > KERNEL_HEAP_SIZE / sizeof(struct Thread))
        return 0;
    u32 size = PRIORITIES * sizeof(struct Chain) + sizeof(struct Process) +
               threads * sizeof(struct Thread) + events * sizeof(struct Event);
    return size + 4 * sizeof(u32) <= KERNEL_HEAP_SIZE;
}

// A(9C)
void set_configuration(u32 events, u32 threads, u32 stack) {
    // いま動いているスレッドの置き場は、いつも要る。
    if (!threads || !fits_kernel_memory(events, threads))
        return;
    u32 was_enabled = enter_critical_section();
    set_up_kernel(events, threads, stack);
    if (was_enabled)
        exit_critical_section();
}

// A(9F)
void set_memory_size(u32 megabytes) {
    if (megabytes != 2 && megabytes != 8)
        return;
    MEMORY_CONTROL = (MEMORY_CONTROL & ~0x700) | (megabytes == 8 ? 0x300 : 0);
    MEGABYTES = megabytes;
}

// A(A0)
void reboot(void) {
    ((void (*)(void))0xBFC00000)();
}

// B(56)
u32 *get_c_table(void) {
    return c_table;
}

// B(57)
u32 *get_b_table(void) {
    return b_table;
}

// A(B4)
u32 get_system_information(u32 index) {
    static const u16 values[] = {0, 0x400, 0, 0x200, 0, 0, 1, 1, 1};
    switch (index) {
    case 0:
        return kernel_date;
    case 1:
        return 3;
    case 2:
        return (u32)kernel_version;
    case 5:
        return MEGABYTES << 10;
    default:
        return index >= 6 && index < 6 + sizeof(values) / sizeof(*values) ? values[index - 6] : 0;
    }
}

// A(2F)
u32 random(void) {
    random_value = random_value * 0x41C64E6D + 0x3039;
    return random_value >> 16 & 0x7FFF;
}

// A(30)
void seed_random(u32 seed) {
    random_value = seed;
}

typedef int Compare(const void *, const void *);

static void swap(u8 *left, u8 *right, u32 width) {
    for (; width; width--) {
        u8 value = *left;
        *left++ = *right;
        *right++ = value;
    }
}

// `root` から下を、親のほうが大きくなるように並べる。
static void sift(u8 *base, u32 root, u32 count, u32 width, Compare *compare) {
    for (;;) {
        u32 child = 2 * root + 1;
        if (child >= count)
            return;
        if (child + 1 < count && compare(base + child * width, base + (child + 1) * width) < 0)
            child++;
        if (compare(base + root * width, base + child * width) >= 0)
            return;
        swap(base + root * width, base + child * width, width);
        root = child;
    }
}

// A(31)
void sort(u8 *base, u32 count, u32 width, Compare *compare) {
    for (u32 root = count / 2; root; root--)
        sift(base, root - 1, count, width, compare);
    for (; count > 1; count--) {
        swap(base, base + (count - 1) * width, width);
        sift(base, 0, count - 1, width, compare);
    }
}

// A(35)
const u8 *search_linear(const void *key, const u8 *base, u32 count, u32 width, Compare *compare) {
    for (; count; count--, base += width)
        if (!compare(key, base))
            return base;
    return 0;
}

// A(36)
const u8 *search_sorted(const void *key, const u8 *base, u32 count, u32 width, Compare *compare) {
    while (count) {
        const u8 *middle = base + count / 2 * width;
        int order = compare(key, middle);
        if (!order)
            return middle;
        if (order > 0) {
            base = middle + width;
            count -= count / 2 + 1;
        } else {
            count /= 2;
        }
    }
    return 0;
}

// 漢字でない文字の入っている範囲。区・始まりの点・終わりの点。
static const u8 symbol_ranges[][3] = {
    {1, 1, 94},  {2, 1, 14},  {2, 26, 33}, {2, 42, 48}, {2, 60, 74},
    {2, 82, 89}, {2, 94, 94}, {3, 16, 25}, {3, 33, 58}, {3, 65, 90},
    {4, 1, 83},  {5, 1, 86},  {6, 1, 24},  {6, 33, 56}, {7, 1, 33},
    {7, 49, 81}, {8, 1, 32},
};
#define FIRST_KANJI_ROW 16
#define KANJI_COUNT 2965

// Shift_JIS の文字の、絵の並びの中での順番。漢字かどうかを `is_kanji` に入れる。無ければ -1。
static int find_glyph(u32 code, int *is_kanji) {
    u32 high = code >> 8 & 0xFF;
    u32 low = code & 0xFF;
    if (high < 0x81 || high > 0x98 || low < 0x40 || low == 0x7F || low > 0xFC)
        return -1;
    u32 cell = low - 0x40 - (low > 0x7F);
    u32 row = (high - 0x81) * 2 + 1 + cell / ROW_CELLS;
    cell = cell % ROW_CELLS + 1;
    *is_kanji = row >= FIRST_KANJI_ROW;
    if (*is_kanji) {
        u32 index = (row - FIRST_KANJI_ROW) * ROW_CELLS + cell - 1;
        return index < KANJI_COUNT ? (int)index : -1;
    }
    int index = 0;
    for (u32 range = 0; range < sizeof(symbol_ranges) / sizeof(*symbol_ranges); range++) {
        const u8 *entry = symbol_ranges[range];
        if (entry[0] == row && cell >= entry[1] && cell <= entry[2])
            return index + cell - entry[1];
        index += entry[2] - entry[1] + 1;
    }
    return -1;
}

// B(53)
u32 get_font_offset(u32 code) {
    int is_kanji;
    int index = find_glyph(code, &is_kanji);
    return index < 0 ? -1 : index * GLYPH_SIZE;
}

// B(51)
u32 get_font_address(u32 code) {
    int is_kanji;
    int index = find_glyph(code, &is_kanji);
    if (index < 0)
        return -1;
    return (is_kanji ? KANJI : SYMBOLS) + index * GLYPH_SIZE;
}

// 電源を入れたあと、RAM の準備ができてから始まる。
void __attribute__((noreturn)) boot(void) {
    memcpy((void *)0x80000200, a_table, sizeof(a_table));
    install_call_vectors();
    install_exception_vector();
    // 本体では、設定は8MBのまま、2MBと書かれている。
    MEGABYTES = 2;
    set_up_kernel(DEFAULT_EVENTS, DEFAULT_THREADS, DEFAULT_STACK);
    send_video_control(0);
    init_files();
    exit_critical_section();
    // ディスクが入るまで待つ。
    for (;;)
        boot_disc();
}
