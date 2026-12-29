// メモリーカードの中のファイル。割り込みの中では動かないので、ROM に置いたまま使う。

#include "kernel.h"

// `open` の設定。
#define MODE_CREATE (1 << 9)
#define MODE_BACKGROUND (1 << 15)
#define MODE_BLOCKS(mode) ((mode) >> 16)

// 目次の項目の状態。下の4ビットは、ファイルの中のどこかを表す。
enum { STATE_USED = 0x50, STATE_FREE = 0xA0 };
enum { PART_FIRST = 1, PART_MIDDLE = 2, PART_LAST = 3 };
#define STATE_KIND(state) ((state) & ~0xF)

#define NAME_LENGTH 20

static u32 formats_automatically;
static u32 finds_deleted;

// 名前で探す機能の、続きの場所。
static struct {
    struct CardSlot *slot;
    u32 next;
    char pattern[NAME_LENGTH + 1];
} search;

// 失敗の理由を残して、`result` を返す。
static u32 fail(struct File *file, u32 error, u32 result) {
    file->error = error;
    return result;
}

static u32 wait_for_job(struct CardSlot *slot) {
    while (slot->job)
        ;
    return slot->result;
}

static void wait_until_free(const struct CardSlot *slot) {
    while (is_card_busy(slot))
        ;
}

// 先に始まっている仕事が終わるのを待ってから、1つの仕事を最後まで進める。
static u32 run_job(struct CardSlot *slot, u32 port, u32 job) {
    while (!start_card_job(port, job, 1))
        ;
    return wait_for_job(slot);
}

static u32 write_sector(struct CardSlot *slot, u32 port, u32 sector) {
    slot->work[CARD_SECTOR_SIZE - 1] = card_checksum(slot->work);
    return write_card(port, sector, slot->work) &&
           wait_for_card(port >> 4) == CARD_STATUS_READY;
}

static u32 write_entry(struct CardSlot *slot, u32 port, u32 block) {
    clear_memory(slot->work, CARD_SECTOR_SIZE);
    memcpy(slot->work, &slot->entries[block], sizeof(slot->entries[block]));
    // 目次は、代わりのセクターからは読まれない。
    if (write_sector(slot, port, 1 + block))
        return 1;
    // 途中まで書いた目次を、使い続けない。
    slot->is_loaded = 0;
    return 0;
}

static u32 format(struct CardSlot *slot, u32 port) {
    wait_until_free(slot);
    slot->is_loaded = 0;
    make_card_header(slot->work);
    // ほかの書き込みでは、差しかえられたカードの目次を上書きしないように、失敗させる。
    accept_new_card();
    if (!write_sector(slot, port, 0) || !write_sector(slot, port, CARD_TEST_SECTOR))
        return 0;
    clear_memory(slot->work, CARD_SECTOR_SIZE);
    *(u32 *)slot->work = -1;
    for (u32 index = 0; index < CARD_BROKEN; index++) {
        slot->broken[index] = -1;
        if (!write_sector(slot, port, 1 + CARD_BLOCKS + index))
            return 0;
    }
    for (u32 block = 0; block < CARD_BLOCKS; block++) {
        struct CardEntry *entry = &slot->entries[block];
        clear_memory(entry, sizeof(*entry));
        entry->state = STATE_FREE;
        entry->next = LAST_BLOCK;
        if (!write_entry(slot, port, block))
            return 0;
    }
    slot->is_loaded = 1;
    return 1;
}

static struct CardSlot *find_slot(struct File *file) {
    // 1つの端子に2枚以上は、つなげない。
    if (file->port == 0x00 || file->port == 0x10)
        return &card_slots[file->port >> 4];
    file->error = ERROR_GENERAL;
    return 0;
}

// 目次を使えるようにする。使えなければ0を返す。
static struct CardSlot *prepare(struct File *file, u32 is_hurried) {
    struct CardSlot *slot = find_slot(file);
    if (!slot || (is_hurried && slot->is_loaded))
        return slot;
    wait_for_job(slot);
    // 差しかえられていたら、覚えている目次は使われない。
    u32 result = slot->is_loaded ? run_job(slot, file->port, CARD_JOB_CHECK) : CARD_NEW;
    if (result == CARD_NEW) {
        result = run_job(slot, file->port, CARD_JOB_LOAD);
        if (result == CARD_NEW && formats_automatically && format(slot, file->port))
            result = CARD_DONE;
    }
    if (result == CARD_DONE)
        return slot;
    file->error = ERROR_GENERAL;
    return 0;
}

static int matches(const char *pattern, const char *name) {
    // 保存するときと同じで、NAME_LENGTH から先は使わない。
    for (u32 left = NAME_LENGTH; left; left--, pattern++, name++) {
        if (*pattern == '*')
            return 1;
        if (*pattern != *name && (*pattern != '?' || !*name))
            return 0;
        if (!*pattern)
            break;
    }
    return 1;
}

// `block` から順に、名前の合うファイルの始まりを探す。無ければ CARD_BLOCKS を返す。
static u32 find_file(const struct CardSlot *slot, const char *pattern, u32 kind, u32 block) {
    for (; block < CARD_BLOCKS; block++) {
        const struct CardEntry *entry = &slot->entries[block];
        if (entry->state == kind + PART_FIRST && matches(pattern, entry->name))
            break;
    }
    return block;
}

// 空いているブロックをつないで、新しいファイルを作る。始まりのブロックを返す。
static u32 create(struct CardSlot *slot, struct File *file, const char *name, u32 count) {
    u32 available = 0;
    for (u32 block = 0; block < CARD_BLOCKS; block++)
        available += STATE_KIND(slot->entries[block].state) == STATE_FREE;
    if (!count || count > available)
        return fail(file, count ? ERROR_NO_SPACE : ERROR_INVALID, CARD_BLOCKS);
    // 番号の小さいほうから使う。次のブロックの番号が先に決まるように、後ろから書く。
    u32 next = LAST_BLOCK;
    for (u32 block = CARD_BLOCKS; block--;) {
        struct CardEntry *entry = &slot->entries[block];
        // `available` は、この空きが前から何番目か。
        if (STATE_KIND(entry->state) != STATE_FREE || available-- > count)
            continue;
        u32 part = !available ? PART_FIRST : next == LAST_BLOCK ? PART_LAST : PART_MIDDLE;
        clear_memory(entry, sizeof(*entry));
        entry->state = STATE_USED + part;
        entry->next = next;
        if (part == PART_FIRST) {
            entry->size = count * CARD_BLOCK_SIZE;
            copy_text_limited(entry->name, name, NAME_LENGTH);
        }
        if (!write_entry(slot, file->port, block))
            return fail(file, ERROR_GENERAL, CARD_BLOCKS);
        next = block;
    }
    return next;
}

// A(65)
u32 open_card_file(struct File *file, const char *path, u32 mode) {
    struct CardSlot *slot = prepare(file, mode & MODE_BACKGROUND);
    if (!slot)
        return 1;
    u32 block = find_file(slot, path, STATE_USED, 0);
    if (mode & MODE_CREATE) {
        if (block < CARD_BLOCKS)
            return fail(file, ERROR_EXISTS, 1);
        block = create(slot, file, path, MODE_BLOCKS(mode));
        if (block == CARD_BLOCKS)
            return 1;
    } else if (block == CARD_BLOCKS) {
        return fail(file, ERROR_NOT_FOUND, 1);
    }
    file->lba = block;
    file->size = slot->entries[block].size;
    return 0;
}

static u32 transfer(struct File *file, u8 *target, u32 length, u32 job) {
    struct CardSlot *slot = find_slot(file);
    if (!slot)
        return -1;
    if ((length | file->position) % CARD_SECTOR_SIZE || file->position >= file->size)
        return fail(file, ERROR_INVALID, -1);
    // 大きさが半端なファイルでも、セクターの途中では止まれない。
    u32 available = (file->size - file->position + CARD_SECTOR_SIZE - 1) & -CARD_SECTOR_SIZE;
    if (length > available)
        length = available;
    if (!length)
        return 0;
    u32 is_background = file->status & MODE_BACKGROUND;
    // 前の仕事が終わる前に、置き場を書き換えない。
    if (is_background && is_card_busy(slot))
        return fail(file, ERROR_GENERAL, -1);
    wait_until_free(slot);
    if (!slot->is_loaded)
        return fail(file, ERROR_GENERAL, -1);
    slot->file_number = file->number;
    slot->block = file->lba;
    slot->position = file->position;
    slot->target = target;
    slot->left = length;
    if (is_background) {
        file->position += length;
        start_card_job(file->port, job, 0);
        return 0;
    }
    if (run_job(slot, file->port, job) != CARD_DONE)
        return fail(file, ERROR_GENERAL, -1);
    file->position += length;
    return length;
}

// A(66)
u32 read_card_file(struct File *file, void *target, u32 length) {
    return transfer(file, target, length, CARD_JOB_READ);
}

// A(67)
u32 write_card_file(struct File *file, const void *source, u32 length) {
    return transfer(file, (u8 *)source, length, CARD_JOB_WRITE);
}

// A(6A)
struct FileEntry *find_next_card_file(struct File *file, struct FileEntry *entry) {
    (void)file;
    if (!search.slot || !search.slot->is_loaded)
        return 0;
    u32 kind = finds_deleted ? STATE_FREE : STATE_USED;
    u32 block = find_file(search.slot, search.pattern, kind, search.next);
    if (block == CARD_BLOCKS)
        return 0;
    search.next = block + 1;
    const struct CardEntry *found = &search.slot->entries[block];
    clear_memory(entry, sizeof(*entry));
    // 20文字いっぱいの名前では、終わりの印が次の場所に入る。
    memcpy(entry->name, found->name, sizeof(entry->name));
    entry->attributes = kind;
    entry->size = found->size;
    entry->lba = (1 + block) * (CARD_BLOCK_SIZE / CARD_SECTOR_SIZE);
    return entry;
}

// A(69)
struct FileEntry *find_first_card_file(struct File *file, const char *path,
                                       struct FileEntry *entry) {
    search.slot = prepare(file, 1);
    search.next = 0;
    copy_text_limited(search.pattern, path, NAME_LENGTH);
    return find_next_card_file(file, entry);
}

// ファイルの全部のブロックを、`kind` の状態に変える。
static u32 change_kind(struct CardSlot *slot, struct File *file, u32 block, u32 kind) {
    for (u32 left = CARD_BLOCKS; left && block < CARD_BLOCKS; left--) {
        struct CardEntry *entry = &slot->entries[block];
        entry->state = kind + (entry->state & 0xF);
        if (!write_entry(slot, file->port, block))
            return fail(file, ERROR_GENERAL, 0);
        block = entry->next;
    }
    return 1;
}

// A(6B)
u32 erase_card_file(struct File *file, const char *path) {
    struct CardSlot *slot = prepare(file, 0);
    if (!slot)
        return 0;
    u32 block = find_file(slot, path, STATE_USED, 0);
    if (block == CARD_BLOCKS)
        return fail(file, ERROR_NOT_FOUND, 0);
    return change_kind(slot, file, block, STATE_FREE);
}

// 消したあとで、どのブロックも使われていないか。
static int is_intact(const struct CardSlot *slot, u32 block) {
    u32 size = slot->entries[block].size;
    u32 part = PART_FIRST;
    for (; size; size -= CARD_BLOCK_SIZE) {
        const struct CardEntry *entry = &slot->entries[block];
        if (block >= CARD_BLOCKS || size % CARD_BLOCK_SIZE || entry->state != STATE_FREE + part)
            return 0;
        part = size == 2 * CARD_BLOCK_SIZE ? PART_LAST : PART_MIDDLE;
        block = entry->next;
    }
    return block == LAST_BLOCK;
}

// A(6C)
u32 restore_card_file(struct File *file, const char *path) {
    struct CardSlot *slot = prepare(file, 0);
    if (!slot)
        return 0;
    if (find_file(slot, path, STATE_USED, 0) < CARD_BLOCKS)
        return fail(file, ERROR_EXISTS, 0);
    u32 block = find_file(slot, path, STATE_FREE, 0);
    if (block == CARD_BLOCKS || !is_intact(slot, block))
        return fail(file, ERROR_NOT_FOUND, 0);
    // 先頭から戻すと、途中で止まったときに、続きのブロックがほかのファイルにも使われる。
    return change_kind(slot, file, slot->entries[block].next, STATE_USED) &&
           change_kind(slot, file, block, STATE_USED);
}

// A(6D)
u32 format_card(struct File *file) {
    struct CardSlot *slot = find_slot(file);
    if (!slot)
        return 0;
    return format(slot, file->port) ? 1 : fail(file, ERROR_GENERAL, 0);
}

// A(6E)
u32 rename_card_file(struct File *old, const char *old_path, struct File *new,
                     const char *new_path) {
    (void)new;
    struct CardSlot *slot = prepare(old, 0);
    if (!slot)
        return 0;
    u32 block = find_file(slot, old_path, STATE_USED, 0);
    if (block == CARD_BLOCKS)
        return fail(old, ERROR_NOT_FOUND, 0);
    if (find_file(slot, new_path, STATE_USED, 0) < CARD_BLOCKS)
        return fail(old, ERROR_EXISTS, 0);
    char *name = slot->entries[block].name;
    clear_memory(name, NAME_LENGTH + 1);
    copy_text_limited(name, new_path, NAME_LENGTH);
    if (write_entry(slot, old->port, block))
        return 1;
    return fail(old, ERROR_GENERAL, 0);
}

// A(AD)
void set_card_auto_format(u32 is_enabled) {
    formats_automatically = is_enabled;
}

// A(55)・A(70)
u32 forget_cards(void) {
    set_card_auto_format(0);
    for (u32 number = 0; number < CARD_SLOTS; number++)
        card_slots[number].is_loaded = 0;
    return 0;
}

// C(1A)
void set_card_find_mode(u32 mode) {
    finds_deleted = mode;
}

// C(1D)
u32 get_card_find_mode(void) {
    return finds_deleted;
}
