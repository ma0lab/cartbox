// メモリの割り当てと、写す・比べる機能。
//
// 比べる機能の戻り値は、資料に「不具合」と書かれている動きのまま、同じにしてある。
// 決まった範囲の外まで写してしまう不具合は、まねしない。

#include "kernel.h"

// 割り当ての1つずつは、先頭の1語に、続く大きさ（バイト）が入っている。
#define FREE 1

struct Heap {
    u32 *start;
    u32 *end;
};
static struct Heap heap;
static struct Heap kernel_heap;

static void init(struct Heap *heap, u32 start, u32 size) {
    u32 first = (start + 3) & ~3;
    u32 end = (start + size) & ~3;
    if (end < first + 4)
        end = first;
    heap->start = (u32 *)first;
    heap->end = (u32 *)end;
    if (end != first)
        *heap->start = (end - first - 4) | FREE;
}

static void *allocate(struct Heap *heap, u32 size) {
    // 切り上げると、あふれる。
    if (size > ~3u)
        return 0;
    size = (size + 3) & ~3;
    for (u32 *block = heap->start; block < heap->end;) {
        u32 *next = block + 1 + *block / 4;
        if (!(*block & FREE)) {
            block = next;
            continue;
        }
        // 続いた空きは、1つにまとめる。
        if (next < heap->end && *next & FREE) {
            *block += (*next & ~FREE) + 4;
            continue;
        }
        u32 available = *block & ~FREE;
        if (available >= size) {
            if (available > size)
                block[1 + size / 4] = (available - size - 4) | FREE;
            *block = size;
            return block + 1;
        }
        block = next;
    }
    return 0;
}

// A(39)
void init_heap(u32 start, u32 size) {
    init(&heap, start, size);
}

// A(33)
void *allocate_memory(u32 size) {
    return allocate(&heap, size);
}

// C(08)
void init_kernel_memory(u32 *start, u32 size) {
    init(&kernel_heap, (u32)start, size);
}

// B(00)
void *allocate_kernel_memory(u32 size) {
    return allocate(&kernel_heap, size);
}

// A(34)・B(01)
void free_memory(u32 *memory) {
    if (memory)
        memory[-1] |= FREE;
}

// A(37)
void *allocate_cleared(u32 count, u32 size) {
    void *memory = allocate_memory(count * size);
    if (memory)
        clear_memory(memory, count * size);
    return memory;
}

// A(38)
void *reallocate(u32 *old, u32 size) {
    if (!old)
        return allocate_memory(size);
    if (!size) {
        free_memory(old);
        return 0;
    }
    u32 old_size = old[-1];
    void *memory = allocate_memory(size);
    if (memory) {
        memcpy(memory, old, old_size < size ? old_size : size);
        free_memory(old);
    }
    return memory;
}

// A(2A)
void *memcpy(void *target, const void *source, int size) {
    u8 *to = target;
    const u8 *from = source;
    if (!to)
        return 0;
    for (; size > 0; size--)
        *to++ = *from++;
    return target;
}

// A(27)
const void *copy_from(const void *source, void *target, int size) {
    u8 *to = target;
    const u8 *from = source;
    if (!from)
        return 0;
    for (; size > 0; size--)
        *to++ = *from++;
    return source;
}

// A(2B)
void *memset(void *target, int value, int size) {
    u8 *to = target;
    if (!to || size <= 0)
        return 0;
    for (; size > 0; size--)
        *to++ = value;
    return target;
}

// A(28)
void *clear_memory(void *target, int size) {
    return memset(target, 0, size);
}

// A(2C)
void *memmove(void *target, const void *source, int size) {
    u8 *to = target;
    const u8 *from = source;
    if (!to)
        return 0;
    if (to < from || to >= from + size)
        return memcpy(target, source, size);
    while (size-- > 0)
        to[size] = from[size];
    return target;
}

// A(2D)・A(29)
int compare_memory(const u8 *left, const u8 *right, int size) {
    if (!left || !right)
        return 0;
    for (; size > 0; size--)
        // 違っていた値の、1つ先の差を返す。
        if (*left++ != *right++)
            return *left - *right;
    return 0;
}

// A(2E)
const u8 *find_byte(const u8 *source, u32 value, int size) {
    if (!source)
        return 0;
    for (; size > 0; size--, source++)
        if (*source == (u8)value)
            return source;
    return 0;
}
