// メモリーカードとのやり取り。V-Blank のたびに1セクターを始め、残りは割り込みで進める。

#include "kernel.h"

#define EVENT_LOW 0xF0000011
#define EVENT_HIGH 0xF4000001

// カードを呼ぶ番号。端子に2枚以上をつなぐ機器のために、下の4ビットを足す。
#define ADDRESS 0x81
#define FLAG_NEW (1 << 3)
#define FLAG_ERROR (1 << 2)
#define GOOD 0x47

// やり取りの中の位置。番地までは、読むときも書くときも同じ。
enum {
    POSITION_FLAG = 1,
    POSITION_ADDRESS = 4,
    POSITION_READ_ACCEPTED = 6,
    POSITION_READ_ADDRESS = 8,
    POSITION_READ_DATA = 10,
    POSITION_READ_CHECKSUM = POSITION_READ_DATA + CARD_SECTOR_SIZE,
    POSITION_WRITE_DATA = 6,
    POSITION_WRITE_CHECKSUM = POSITION_WRITE_DATA + CARD_SECTOR_SIZE,
    POSITION_WRITE_ACCEPTED,
};

struct CardSlot card_slots[CARD_SLOTS];

// いま端子を使っているカード。無ければ0。
static struct CardSlot *current;
static u32 position;
static u32 checksum;
// 前の V-Blank での位置。進んでいなければ、カードが抜かれている。
static u32 seen_position;
static u32 last_port;
static u32 accepts_new;

static struct CardSlot *slot_of(u32 port) {
    return &card_slots[port >> 4 & 1];
}

static int start(u32 port, u32 status, u32 sector, u8 *buffer) {
    struct CardSlot *slot = slot_of(port);
    if (slot->status & CARD_STATUS_BUSY)
        return 0;
    slot->port = port;
    slot->sector = sector;
    slot->buffer = buffer;
    slot->accepts_new = accepts_new;
    accepts_new = 0;
    // ここから先は、割り込みの中で使われる。
    __asm__ volatile("" ::: "memory");
    slot->status = status;
    return 1;
}

// B(50)
void accept_new_card(void) {
    accepts_new = 1;
}

// B(4D)
u32 check_card(u32 port) {
    return start(port, CARD_STATUS_CHECKING, 0, 0);
}

// B(4E)
u32 write_card(u32 port, u32 sector, const u8 *source) {
    return sector <= CARD_SECTORS && start(port, CARD_STATUS_WRITING, sector, (u8 *)source);
}

// B(4F)
u32 read_card(u32 port, u32 sector, u8 *target) {
    return sector <= CARD_SECTORS && start(port, CARD_STATUS_READING, sector, target);
}

// B(58)
u32 get_card_port(void) {
    return last_port;
}

// B(5C)
u32 get_card_status(u32 slot) {
    return card_slots[slot & 1].status;
}

// セクターか、続けて使う仕事が、終わっていないか。
int is_card_busy(const struct CardSlot *slot) {
    return slot->job || slot->status & CARD_STATUS_BUSY;
}

// B(5D)
u32 wait_for_card(u32 slot) {
    u32 status;
    while ((status = get_card_status(slot)) & CARD_STATUS_BUSY)
        ;
    return status;
}

// 先頭のセクターと同じ中身にする。
void make_card_header(u8 *buffer) {
    clear_memory(buffer, CARD_SECTOR_SIZE);
    buffer[0] = 'M';
    buffer[1] = 'C';
    buffer[CARD_SECTOR_SIZE - 1] = 'M' ^ 'C';
}

u32 card_checksum(const u8 *sector) {
    u32 sum = 0;
    for (u32 index = 0; index < CARD_SECTOR_SIZE - 1; index++)
        sum ^= sector[index];
    return sum;
}

// A(AF)
u32 clear_new_card(u32 port) {
    struct CardSlot *slot = slot_of(port);
    if (is_card_busy(slot))
        return 0;
    make_card_header(slot->work);
    accept_new_card();
    return write_card(port, CARD_TEST_SECTOR, slot->work);
}

// 壊れたセクターなら、代わりのセクター。
static u32 replace_broken_sector(const struct CardSlot *slot, u32 sector) {
    for (u32 index = 0; index < CARD_BROKEN; index++)
        if (slot->broken[index] == sector)
            return CARD_REPLACEMENTS + index;
    return sector;
}

// ファイルのいまの位置のセクターを、読むか書くかを始める。
static void move_file(struct CardSlot *slot) {
    u32 block = slot->block;
    for (u32 left = slot->position / CARD_BLOCK_SIZE; left && block < CARD_BLOCKS; left--)
        block = slot->entries[block].next;
    u32 offset = slot->position % CARD_BLOCK_SIZE;
    // 続きのブロックが無ければ、無いセクターを使って失敗させる。
    u32 sector = CARD_SECTORS;
    if (block < CARD_BLOCKS)
        sector = replace_broken_sector(
            slot, ((1 + block) * CARD_BLOCK_SIZE + offset) / CARD_SECTOR_SIZE);
    start(slot->port, slot->job == CARD_JOB_READ ? CARD_STATUS_READING : CARD_STATUS_WRITING,
          sector, slot->target);
}

// いまのセクターの続きを始める。全部終わっていれば0を返す。
static int continue_file(struct CardSlot *slot) {
    slot->target += CARD_SECTOR_SIZE;
    slot->position += CARD_SECTOR_SIZE;
    slot->left -= CARD_SECTOR_SIZE;
    if (!slot->left)
        return 0;
    move_file(slot);
    return 1;
}

// 目次の1セクターを覚えて、次を読む。
static u32 continue_loading(struct CardSlot *slot, u32 was_writing) {
    const u8 *work = slot->work;
    u32 sector = slot->loading;
    u32 is_good = card_checksum(work) == work[CARD_SECTOR_SIZE - 1];
    if (!sector) {
        // 確かめる値が違うだけなら、中のファイルは使える。
        if (work[0] != 'M' || work[1] != 'C')
            return CARD_NEW;
        if (slot->is_new && !was_writing) {
            // 一度書くまで、差し込んだばかりの印が消えない。
            accept_new_card();
            write_card(slot->port, CARD_TEST_SECTOR, slot->work);
            return 0;
        }
    } else if (sector <= CARD_BLOCKS) {
        struct CardEntry *entry = &slot->entries[sector - 1];
        memcpy(entry, work, sizeof(*entry));
        // 読めない項目は、使用中でも空きでもなく、続きも無いことにする。
        if (!is_good) {
            entry->state = 0;
            entry->next = LAST_BLOCK;
        }
    } else {
        slot->broken[sector - 1 - CARD_BLOCKS] = is_good ? *(const u32 *)work : (u32)-1;
    }
    if (sector == CARD_BLOCKS + CARD_BROKEN) {
        slot->is_loaded = 1;
        return CARD_DONE;
    }
    slot->loading = sector + 1;
    read_card(slot->port, sector + 1, slot->work);
    return 0;
}

// 1セクターが終わったあとの、仕事の続き。終わったら、その結果を返す。
static u32 continue_job(struct CardSlot *slot, u32 result, u32 was_writing) {
    if (result != CARD_DONE)
        return result;
    switch (slot->job) {
    case CARD_JOB_LOAD:
        return continue_loading(slot, was_writing);
    case CARD_JOB_READ:
    case CARD_JOB_WRITE:
        return continue_file(slot) ? 0 : CARD_DONE;
    default:
        return CARD_DONE;
    }
}

// やり取りをやめる。許可を残すと、消す人のいない要求で、割り込みが終わらなくなる。
void leave_port(void) {
    if (!current)
        return;
    release_port();
    INTERRUPT_ENABLED &= ~INTERRUPT_CONTROLLER;
    current = 0;
}

static void finish(u32 result) {
    struct CardSlot *slot = current;
    leave_port();
    last_port = slot->port;
    u32 was_writing = slot->status == CARD_STATUS_WRITING;
    slot->status = result == CARD_DONE      ? CARD_STATUS_READY
                   : result == CARD_TIMEOUT ? CARD_STATUS_TIMEOUT
                                            : CARD_STATUS_FAILED;
    if (result == CARD_TIMEOUT || result == CARD_NEW)
        slot->is_loaded = 0;
    u32 job_result = slot->job ? continue_job(slot, result, was_writing) : 0;
    u32 is_silent = slot->is_silent;
    u32 is_file = slot->job >= CARD_JOB_READ;
    u32 file_number = slot->file_number;
    if (job_result) {
        slot->result = job_result;
        slot->job = CARD_JOB_NONE;
    }
    deliver_event(EVENT_LOW, result);
    if (!job_result || is_silent)
        return;
    if (is_file && job_result == CARD_DONE)
        deliver_event(file_number, CARD_DONE);
    deliver_event(EVENT_HIGH, job_result);
}

static u32 last_position(void) {
    return current->status == CARD_STATUS_WRITING ? POSITION_WRITE_ACCEPTED + 2
                                                  : POSITION_READ_CHECKSUM + 1;
}

static u32 next_byte(void) {
    u32 is_writing = current->status == CARD_STATUS_WRITING;
    u32 index = position - POSITION_WRITE_DATA;
    u32 value = 0;
    if (position == POSITION_FLAG)
        return is_writing ? 'W' : 'R';
    if (position == POSITION_ADDRESS)
        value = current->sector >> 8;
    else if (position == POSITION_ADDRESS + 1)
        value = current->sector & 0xFF;
    else if (is_writing && index < CARD_SECTOR_SIZE)
        value = current->buffer[index];
    else if (is_writing && position == POSITION_WRITE_CHECKSUM)
        return checksum;
    checksum ^= value;
    return value;
}

// `position` で受け取った値を確かめる。続けるなら0、終わるならその結果を返す。
static u32 check_answer(u32 value) {
    u32 is_writing = current->status == CARD_STATUS_WRITING;
    u32 accepted = is_writing ? POSITION_WRITE_ACCEPTED : POSITION_READ_ACCEPTED;
    u32 expected;
    if (position == POSITION_FLAG) {
        current->is_new = value & FLAG_NEW;
        if (current->is_new && !current->accepts_new)
            return CARD_NEW;
        if (value & FLAG_ERROR)
            return CARD_FAILED;
        return current->status == CARD_STATUS_CHECKING ? CARD_DONE : 0;
    }
    if (position == POSITION_FLAG + 1)
        expected = 0x5A;
    else if (position == accepted)
        expected = 0x5C;
    else if (position == POSITION_FLAG + 2 || position == accepted + 1)
        expected = 0x5D;
    else if (is_writing || position < POSITION_READ_ADDRESS)
        return 0;
    else if (position == POSITION_READ_ADDRESS)
        expected = current->sector >> 8;
    else if (position == POSITION_READ_ADDRESS + 1)
        expected = current->sector & 0xFF;
    else if (position == POSITION_READ_CHECKSUM)
        expected = checksum;
    else {
        current->buffer[position - POSITION_READ_DATA] = value;
        checksum ^= value;
        return 0;
    }
    return value == expected ? 0 : CARD_FAILED;
}

int is_card_moving(void) {
    return current != 0;
}

// カードの返事の割り込みで呼ばれる。
void continue_card(void) {
    u32 result = check_answer(receive_byte());
    if (!result) {
        position++;
        u32 value = next_byte();
        if (position < last_position()) {
            send_byte(value);
            return;
        }
        // 最後の1つには、返事の合図が無い。
        result = exchange(value) == GOOD ? CARD_DONE : CARD_FAILED;
    }
    finish(result);
}

// V-Blank のたびに呼ばれる。待っているカードがあれば、1セクターを始める。
void advance_cards(void) {
    if (current) {
        if (position == seen_position)
            finish(CARD_TIMEOUT);
        else
            seen_position = position;
        return;
    }
    // 2枚とも待っていれば、交互に進める。
    u32 number = ~last_port >> 4 & 1;
    if (!(card_slots[number].status & CARD_STATUS_BUSY))
        number ^= 1;
    struct CardSlot *slot = &card_slots[number];
    if (!(slot->status & CARD_STATUS_BUSY))
        return;
    current = slot;
    position = POSITION_FLAG;
    seen_position = 0;
    checksum = 0;
    select_port(number);
    if (exchange_more(ADDRESS + (slot->port & 0xF)) < 0) {
        finish(CARD_TIMEOUT);
        return;
    }
    INTERRUPT_ENABLED |= INTERRUPT_CONTROLLER;
    send_byte(next_byte());
}

// 続けて何セクターも使う仕事を始める。動いている間は始められず、0を返す。
u32 start_card_job(u32 port, u32 job, u32 is_silent) {
    struct CardSlot *slot = slot_of(port);
    u32 was_enabled = enter_critical_section();
    u32 is_free = !is_card_busy(slot);
    if (is_free) {
        slot->port = port;
        slot->is_silent = is_silent;
        slot->job = job;
        if (job == CARD_JOB_CHECK) {
            check_card(port);
        } else if (job == CARD_JOB_LOAD) {
            slot->is_loaded = 0;
            slot->loading = 0;
            accept_new_card();
            read_card(port, 0, slot->work);
        } else {
            move_file(slot);
        }
    }
    if (was_enabled)
        exit_critical_section();
    return is_free;
}

// A(AB)
u32 check_card_in_background(u32 port) {
    return start_card_job(port, CARD_JOB_CHECK, 0);
}

// A(AC)
u32 load_card_in_background(u32 port) {
    return start_card_job(port, CARD_JOB_LOAD, 0);
}

// B(4A)
u32 init_cards(u32 reads_pads) {
    u32 was_enabled = enter_critical_section();
    set_pads_enabled(reads_pads);
    leave_port();
    accepts_new = 0;
    for (u32 number = 0; number < CARD_SLOTS; number++) {
        card_slots[number].status = CARD_STATUS_READY;
        card_slots[number].job = CARD_JOB_NONE;
        card_slots[number].is_loaded = 0;
    }
    if (was_enabled)
        exit_critical_section();
    return 0;
}
