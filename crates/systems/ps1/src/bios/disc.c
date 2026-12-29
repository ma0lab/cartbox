// ディスクのドライブと、その中のファイル。
//
// ドライブへの命令は、1つの「仕事」として順に進める。待つ機能は、割り込みを止めて自分で進め、
// 待たない機能は、割り込みで進めて、終わりをイベントで知らせる。

#include "kernel.h"

// 1F801800h から並ぶレジスタ。2つ目からの意味は、1つ目に書いた番号で変わる。
#define DRIVE(register) IO8(0x1800 + (register))
#define DRIVE_HAS_DATA (1 << 6)
#define DRIVE_IS_BUSY (1 << 7)
#define DATA_REQUEST 0x80
#define ALL_INTERRUPTS 0x1F

#define DMA_FROM_DISC 0x11000000

#define DRIVE_DELAY IO32(0x1018)
#define COMMON_DELAY IO32(0x1020)

#define EVENT_DISC 0xF0000003
enum { SPEC_READ = 0x10, SPEC_FINISHED = 0x20, SPEC_END = 0x80, SPEC_ERROR = 0x8000 };

enum { ANSWER_DATA = 1, ANSWER_FINISHED, ANSWER_ACCEPTED, ANSWER_END, ANSWER_ERROR };

enum {
    COMMAND_STATUS = 0x01,
    COMMAND_LOCATE = 0x02,
    COMMAND_READ = 0x06,
    COMMAND_PAUSE = 0x09,
    COMMAND_INIT = 0x0A,
    COMMAND_UNMUTE = 0x0C,
    COMMAND_MODE = 0x0E,
    COMMAND_SEEK = 0x15,
    COMMAND_READ_STREAM = 0x1B,
};
#define STATUS_OPENED (1 << 4)

#define MODE_FAST 0x80
#define MODE_WHOLE_SECTOR 0x20
#define MODE_KEEPS_SIZE 0x10
// 待たずに読む機能の、読み直さない印。
#define MODE_STREAM 0x100

#define SECTORS_PER_SECOND 75
#define LEAD_IN 150

// 仕事が、どの答えを待っているか。
enum Step {
    STEP_NONE,
    // 場所を決めた。続けて、動くか、読む設定をする。
    STEP_LOCATE,
    // 読み方を決めた。続けて、読むか、終わる。
    STEP_MODE,
    // 読み始めた。
    STEP_START,
    STEP_DATA,
    // ほかの命令。
    STEP_COMMAND,
    STEP_FINISH,
};

static struct {
    volatile u32 step;
    u32 is_waited;
    u32 is_successful;
    // 読む数・置く場所・1つの大きさ（4バイト単位）。読まないなら、数は0。
    u32 count;
    u32 *target;
    u32 words;
    u32 mode;
    // 2つ目の答えを待つ命令か。
    u32 needs_finish;
    // 状態の置き場。要らなければ0。
    u8 *status;
} job;

// 仕事を始める前の、割り込みの許可。終わったら戻す。
static u32 was_enabled;

static u8 last_error[2];

static void send(u32 command, const u8 *parameters, u32 count) {
    while (DRIVE(0) & DRIVE_IS_BUSY)
        ;
    DRIVE(0) = 0;
    for (; count; count--)
        DRIVE(2) = *parameters++;
    DRIVE(1) = command;
}

static void send_mode(void) {
    u8 mode = job.mode;
    send(COMMAND_MODE, &mode, 1);
    job.step = STEP_MODE;
}

static void end_job(u32 is_successful, u32 spec) {
    job.step = STEP_NONE;
    job.is_successful = is_successful;
    INTERRUPT_ENABLED = (INTERRUPT_ENABLED & ~INTERRUPT_DISC) | was_enabled;
    if (!job.is_waited)
        deliver_event(EVENT_DISC, spec);
}

// 届いたセクターを、メモリに写す。
static void receive_sector(void) {
    DRIVE(0) = 0;
    DRIVE(3) = 0;
    DRIVE(3) = DATA_REQUEST;
    while (!(DRIVE(0) & DRIVE_HAS_DATA))
        ;
    DMA_ENABLED |= DMA_ENABLED_BIT(DMA_DISC);
    DMA_ADDRESS(DMA_DISC) = (u32)job.target;
    DMA_BLOCKS(DMA_DISC) = 1 << 16 | job.words;
    DMA_CONTROL(DMA_DISC) = DMA_FROM_DISC;
    while (DMA_CONTROL(DMA_DISC) & DMA_IS_ACTIVE)
        ;
    DRIVE(3) = 0;
    job.target += job.words;
    job.count--;
}

static void acknowledge(void) {
    DRIVE(0) = 1;
    DRIVE(3) = ALL_INTERRUPTS;
    DRIVE(0) = 0;
    INTERRUPT_REQUEST = ~INTERRUPT_DISC;
}

static void accept(void) {
    switch (job.step) {
    case STEP_LOCATE:
        if (job.count) {
            send_mode();
            return;
        }
        send(COMMAND_SEEK, 0, 0);
        job.needs_finish = 1;
        job.step = STEP_COMMAND;
        return;
    case STEP_MODE:
        if (!job.count) {
            end_job(1, SPEC_FINISHED);
            return;
        }
        send(job.mode & MODE_STREAM ? COMMAND_READ_STREAM : COMMAND_READ, 0, 0);
        job.step = STEP_START;
        return;
    case STEP_START:
        job.step = STEP_DATA;
        return;
    case STEP_COMMAND:
        if (job.needs_finish)
            job.step = STEP_FINISH;
        else
            end_job(1, SPEC_FINISHED);
    }
}

// 届いた答えを1つ受け取り、仕事を先へ進める。
static void advance_job(void) {
    DRIVE(0) = 1;
    u32 answer = DRIVE(3) & 7;
    if (!answer)
        return;
    u8 status = DRIVE(1);
    if (answer == ANSWER_ERROR) {
        last_error[0] = status;
        last_error[1] = DRIVE(1);
    }
    int is_data = answer == ANSWER_DATA && job.step == STEP_DATA;
    // 前の Init の途中に送った Init は、答えが無いまま捨てられる。前の分の終わりを待つ。
    int is_finished =
        answer == ANSWER_FINISHED &&
        (job.step == STEP_FINISH || (job.step == STEP_COMMAND && !(DRIVE(0) & DRIVE_IS_BUSY)));
    if (is_data)
        receive_sector();
    acknowledge();
    if (is_data) {
        if (job.count)
            return;
        send(COMMAND_PAUSE, 0, 0);
        job.needs_finish = 1;
        job.step = STEP_COMMAND;
        // 知らせた先で、次の仕事が始まることがある。
        if (!job.is_waited)
            deliver_event(EVENT_DISC, SPEC_READ);
        return;
    }
    // それ以外の、前の命令の残りは、捨てる。
    if (answer == ANSWER_ERROR)
        end_job(0, SPEC_ERROR);
    else if (answer == ANSWER_END)
        end_job(0, SPEC_END);
    else if (is_finished)
        end_job(1, SPEC_FINISHED);
    else if (answer == ANSWER_ACCEPTED) {
        if (job.step == STEP_COMMAND && job.status)
            *job.status = status;
        accept();
    }
}

static u32 check_disc(void) {
    if (!job.step || job.is_waited || !is_requested(INTERRUPT_DISC))
        return 0;
    INTERRUPT_REQUEST = ~INTERRUPT_DISC;
    advance_job();
    return_from_exception();
}

void enqueue_disc(void) {
    static struct Handler handler;
    enqueue(0, &handler, check_disc);
}

// 新しい仕事を用意する。直接送られた命令の答えが残っていれば捨てる。
static void prepare_job(u32 is_waited) {
    if (job.step) {
        // 前の仕事を、最後まで進める。許可を切る前に、割り込みの中で終わっていることもある。
        do {
            INTERRUPT_ENABLED &= ~INTERRUPT_DISC;
            advance_job();
        } while (job.step);
        INTERRUPT_ENABLED |= was_enabled;
    }
    was_enabled = INTERRUPT_ENABLED & INTERRUPT_DISC;
    INTERRUPT_ENABLED &= ~INTERRUPT_DISC;
    DRIVE(0) = 1;
    DRIVE(2) = ALL_INTERRUPTS;
    // 残っている答えを確かめないと、届いた命令が始まらない。
    while (DRIVE(0) & DRIVE_IS_BUSY)
        acknowledge();
    acknowledge();
    clear_memory(&job, sizeof(job));
    job.is_waited = is_waited;
}

static void set_reading(u32 count, void *target, u32 mode) {
    job.count = count;
    job.target = target;
    job.mode = mode;
    job.words = mode & MODE_KEEPS_SIZE     ? 0x918 / 4
                : mode & MODE_WHOLE_SECTOR ? 0x924 / 4
                                           : SECTOR_SIZE / 4;
}

static void start_command(u32 command, u32 needs_finish) {
    job.needs_finish = needs_finish;
    job.step = STEP_COMMAND;
    send(command, 0, 0);
}

static void start_locating(const u8 *time) {
    job.step = STEP_LOCATE;
    send(COMMAND_LOCATE, time, 3);
}

// 待つ機能。
static u32 finish_waiting(void) {
    while (job.step)
        advance_job();
    return job.is_successful;
}

static u32 run_command(u32 command, u32 needs_finish, u8 *status) {
    prepare_job(1);
    job.status = status;
    start_command(command, needs_finish);
    return finish_waiting();
}

static u8 to_decimal_digits(u32 value) {
    return value / 10 << 4 | value % 10;
}

static u32 read_sectors(u32 lba, u32 count, void *target) {
    if (!count)
        return 1;
    u32 position = lba + LEAD_IN;
    u32 seconds = position / SECTORS_PER_SECOND;
    u8 time[3] = {
        to_decimal_digits(seconds / 60),
        to_decimal_digits(seconds % 60),
        to_decimal_digits(position % SECTORS_PER_SECOND),
    };
    prepare_job(1);
    set_reading(count, target, MODE_FAST);
    start_locating(time);
    return finish_waiting();
}

// 待たない機能。
static void begin_in_background(void) {
    prepare_job(0);
}

static u32 leave_in_background(void) {
    INTERRUPT_ENABLED |= INTERRUPT_DISC;
    return 1;
}

// A(78)
u32 seek_in_background(const u8 *time) {
    begin_in_background();
    start_locating(time);
    return leave_in_background();
}

// A(7C)
u32 get_status_in_background(u8 *status) {
    begin_in_background();
    job.status = status;
    start_command(COMMAND_STATUS, 0);
    return leave_in_background();
}

// A(7E)
u32 read_in_background(u32 count, void *target, u32 mode) {
    begin_in_background();
    set_reading(count, target, mode);
    send_mode();
    return leave_in_background();
}

// A(81)
u32 set_mode_in_background(u32 mode) {
    begin_in_background();
    job.mode = mode;
    send_mode();
    return leave_in_background();
}

// A(94)
void get_disc_error(u32 *status, u32 *reason) {
    *status = last_error[0];
    *reason = last_error[1];
}

// A(A5)
u32 read_disc(u32 count, u32 lba, void *target) {
    return read_sectors(lba, count, target) ? count : -1;
}

// A(A6)
u32 get_disc_status(void) {
    u8 status;
    return run_command(COMMAND_STATUS, 0, &status) ? status : -1;
}

// ここから、ファイルの一覧。

#define VOLUME_LBA 16
#define ROOT 1

// 全部のフォルダの表と、最後に見たフォルダの1セクター。
static u32 folder_table[SECTOR_SIZE / 4];
static u32 folder_table_size;
static u32 folder_sector[SECTOR_SIZE / 4];
static u32 folder_sector_lba;
static u32 current_folder = ROOT;

// フォルダの中を順に探しているところ。
struct Search {
    u32 lba;
    u32 size;
    u32 offset;
    char pattern[32];
};
static struct Search search;

// そろっていない番地にある、4バイトの数。
static u32 read_u32(const u8 *bytes) {
    return bytes[0] | bytes[1] << 8 | bytes[2] << 16 | (u32)bytes[3] << 24;
}

// フォルダの1セクターの置き場を、ほかの用に貸す。次にファイルを探すまで使える。
u32 *borrow_sector(void) {
    folder_sector_lba = 0;
    return folder_sector;
}

static int load_volume(void) {
    folder_table_size = 0;
    folder_sector_lba = 0;
    current_folder = ROOT;
    if (!read_sectors(VOLUME_LBA, 1, folder_sector))
        return 0;
    const u8 *volume = (const u8 *)folder_sector;
    if (compare_text_limited((const i8 *)volume + 1, (const i8 *)"CD001", 5))
        return 0;
    u32 size = read_u32(volume + 0x84);
    if (!read_sectors(read_u32(volume + 0x8C), 1, folder_table))
        return 0;
    folder_table_size = size < SECTOR_SIZE ? size : SECTOR_SIZE;
    return 1;
}

// ディスクが入れ替わっていれば、フォルダの表を読み直す。
static int is_volume_ready(void) {
    u8 status = 0;
    if (!run_command(COMMAND_STATUS, 0, &status))
        return 0;
    return (folder_table_size && !(status & STATUS_OPENED)) || load_volume();
}

static int is_separator(char character) {
    return character == '\\' || character == '/';
}

// 表の `number` 番目のフォルダ。`parent` と `name` が合うものを探すときは、`number` を0にする。
static const u8 *find_folder(u32 *number, u32 parent, const char *name, u32 length) {
    const u8 *table = (const u8 *)folder_table;
    u32 index = 1;
    for (u32 offset = 0; offset + 8 < folder_table_size && table[offset]; index++) {
        const u8 *folder = table + offset;
        u32 size = folder[0];
        if (*number == index)
            return folder;
        if (!*number && index != ROOT && size == length &&
            (u32)(folder[6] | folder[7] << 8) == parent) {
            u32 same = 0;
            while (same < length && to_upper(folder[8 + same]) == to_upper(name[same]))
                same++;
            if (same == length) {
                *number = index;
                return folder;
            }
        }
        offset += 8 + size + (size & 1);
    }
    return 0;
}

// `path` のフォルダの番号。`end` は、その最後の次。無ければ0。
static u32 follow_path(const char *path, const char *end) {
    u32 folder = path < end && is_separator(*path) ? ROOT : current_folder;
    while (path < end) {
        const char *name = path;
        while (path < end && !is_separator(*path))
            path++;
        if (path != name) {
            u32 number = 0;
            if (!find_folder(&number, folder, name, path - name))
                return 0;
            folder = number;
        }
        path++;
    }
    return folder;
}

// 「?」はどの1文字にも、「*」は残りの全部に合う。版の番号（;1）は、書かなくてもよい。
static int matches(const char *pattern, const u8 *name, u32 length) {
    for (u32 index = 0;; index++) {
        char expected = pattern[index];
        if (expected == '*')
            return 1;
        if (!expected)
            return index == length || name[index] == ';';
        if (index == length)
            return expected == ';';
        if (expected != '?' && to_upper(expected) != to_upper(name[index]))
            return 0;
    }
}

// `path` に合うものを探す用意をする。
static int start_search(struct Search *search, const char *path) {
    if (!is_volume_ready())
        return 0;
    const char *name = path;
    for (const char *next = path; *next; next++)
        if (is_separator(*next))
            name = next + 1;
    u32 number = follow_path(path, name);
    const u8 *folder = number ? find_folder(&number, 0, 0, 0) : 0;
    if (!folder)
        return 0;
    search->lba = read_u32(folder + 2);
    // 大きさは、先頭の項目（このフォルダ自身）に書かれている。
    search->size = SECTOR_SIZE;
    search->offset = 0;
    copy_text_limited(search->pattern, name, sizeof(search->pattern) - 1);
    search->pattern[sizeof(search->pattern) - 1] = 0;
    return 1;
}

// 次に合うものを `entry` に入れる。
static int find_next(struct Search *search, struct FileEntry *entry, u32 allows_folders) {
    while (search->offset < search->size) {
        u32 lba = search->lba + search->offset / SECTOR_SIZE;
        if (folder_sector_lba != lba) {
            folder_sector_lba = 0;
            if (!read_sectors(lba, 1, folder_sector))
                return 0;
            folder_sector_lba = lba;
        }
        const u8 *record = (const u8 *)folder_sector + search->offset % SECTOR_SIZE;
        if (!search->offset)
            search->size = read_u32(record + 0x0A);
        if (!record[0]) {
            // 項目は、セクターをまたがない。
            search->offset = (search->offset / SECTOR_SIZE + 1) * SECTOR_SIZE;
            continue;
        }
        search->offset += record[0];
        const u8 *name = record + 0x21;
        u32 length = record[0x20];
        // このフォルダ自身と、1つ上のフォルダ。
        if (length == 1 && name[0] <= 1)
            continue;
        if ((record[0x19] & 2 && !allows_folders) || !matches(search->pattern, name, length))
            continue;
        clear_memory(entry, sizeof(*entry));
        memcpy(entry->name, name, length < sizeof(entry->name) ? length : sizeof(entry->name) - 1);
        entry->size = read_u32(record + 0x0A);
        entry->lba = read_u32(record + 2);
        return 1;
    }
    return 0;
}

static int find_file(const char *path, struct FileEntry *entry) {
    struct Search search;
    return start_search(&search, path) && find_next(&search, entry, 0);
}

// A(A4)
u32 get_file_lba(const char *path) {
    struct FileEntry entry;
    const char *colon = find_first(path, ':');
    return find_file(colon ? colon + 1 : path, &entry) ? entry.lba : -1;
}

// A(5F)
u32 open_disc_file(struct File *file, const char *path, u32 mode) {
    (void)mode;
    struct FileEntry entry;
    if (!find_file(path, &entry)) {
        file->error = ERROR_NOT_FOUND;
        return 1;
    }
    file->position = 0;
    file->size = entry.size;
    file->lba = entry.lba;
    return 0;
}

// A(60)
u32 read_disc_file(struct File *file, void *target, u32 length) {
    if (file->position >= file->size || (file->position | length) % SECTOR_SIZE) {
        file->error = ERROR_INVALID;
        return -1;
    }
    u32 left = (file->size - file->position + SECTOR_SIZE - 1) & ~(SECTOR_SIZE - 1);
    if (length > left)
        length = left;
    u32 lba = file->lba + file->position / SECTOR_SIZE;
    if (!read_sectors(lba, length / SECTOR_SIZE, target)) {
        file->error = ERROR_GENERAL;
        return -1;
    }
    file->position += length;
    return length;
}

// A(61)
u32 close_disc_file(struct File *file) {
    (void)file;
    return 0;
}

// A(63)
struct FileEntry *find_next_disc_file(struct File *file, struct FileEntry *entry) {
    (void)file;
    return find_next(&search, entry, 1) ? entry : 0;
}

// A(62)
struct FileEntry *find_first_disc_file(struct File *file, const char *path,
                                       struct FileEntry *entry) {
    return start_search(&search, path) ? find_next_disc_file(file, entry) : 0;
}

// A(64)
u32 change_disc_folder(struct File *file, const char *path) {
    u32 previous = current_folder;
    // 本体の BIOS も、いつも読み直す。
    if (!load_volume()) {
        file->error = ERROR_GENERAL;
        return 0;
    }
    current_folder = previous;
    u32 folder = follow_path(path, path + text_length(path));
    if (!folder) {
        file->error = ERROR_NOT_FOUND;
        return 0;
    }
    current_folder = folder;
    return 1;
}

// A(54)・A(71)
u32 init_disc(void) {
    DRIVE_DELAY = 0x00020943;
    COMMON_DELAY = 0x00001325;
    DRIVE(0) = 0;
    DRIVE(3) = 0;
    folder_table_size = 0;
    current_folder = ROOT;
    run_command(COMMAND_STATUS, 0, 0);
    run_command(COMMAND_STATUS, 0, 0);
    u32 is_ready = run_command(COMMAND_INIT, 1, 0);
    run_command(COMMAND_UNMUTE, 0, 0);
    return is_ready;
}

// A(56)・A(72)
u32 stop_disc_jobs(void) {
    if (!job.step)
        return 1;
    INTERRUPT_ENABLED &= ~INTERRUPT_DISC;
    u32 enabled = was_enabled;
    job.step = STEP_NONE;
    run_command(COMMAND_PAUSE, 1, 0);
    INTERRUPT_ENABLED |= enabled;
    return 1;
}
