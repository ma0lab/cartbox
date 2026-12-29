// PS1 の互換BIOSの、C で書いた部分に共通する宣言。
//
// 名前の後ろの A(nn)・B(nn)・C(nn) は、ゲームから呼ぶときの番号。
// 引数・戻り値・表の形は、公開されている資料（psx-spx の kernelbios）に合わせてある。

#pragma once

typedef unsigned char u8;
typedef unsigned short u16;
typedef unsigned int u32;
typedef signed char i8;

#define IO8(address) (*(volatile u8 *)(0x1F800000 + (address)))
#define IO16(address) (*(volatile u16 *)(0x1F800000 + (address)))
#define IO32(address) (*(volatile u32 *)(0x1F800000 + (address)))

// 割り込みの要求と許可。要求は、0を書いたビットが消える。
#define INTERRUPT_REQUEST IO32(0x1070)
#define INTERRUPT_ENABLED IO32(0x1074)
#define INTERRUPT_VBLANK (1 << 0)
#define INTERRUPT_DISC (1 << 2)
#define INTERRUPT_TIMER0 (1 << 4)
#define INTERRUPT_CONTROLLER (1 << 7)

// DMA。`channel` は、どの部品と受け渡すか。
#define DMA_ADDRESS(channel) IO32(0x1080 + 0x10 * (channel))
#define DMA_BLOCKS(channel) IO32(0x1084 + 0x10 * (channel))
#define DMA_CONTROL(channel) IO32(0x1088 + 0x10 * (channel))
#define DMA_IS_ACTIVE (1 << 24)
#define DMA_ENABLED IO32(0x10F0)
#define DMA_ENABLED_BIT(channel) (8 << 4 * (channel))
#define DMA_INTERRUPT IO32(0x10F4)
#define DMA_VIDEO 2
#define DMA_DISC 3

// 起動したときの設定。
#define DEFAULT_THREADS 4
#define DEFAULT_EVENTS 16
#define DEFAULT_STACK 0x801FFF00
// ディスクの1セクターに入る、ファイルの中身の大きさ。
#define SECTOR_SIZE 0x800

// ファイルの機能の、失敗の理由。
enum {
    ERROR_NOT_FOUND = 0x02,
    ERROR_NOT_OPEN = 0x09,
    ERROR_GENERAL = 0x10,
    ERROR_EXISTS = 0x11,
    ERROR_OTHER_DEVICE = 0x12,
    ERROR_UNKNOWN_DEVICE = 0x13,
    ERROR_INVALID = 0x16,
    ERROR_TOO_MANY_FILES = 0x18,
    ERROR_NO_SPACE = 0x1C,
};

// 例外の処理の、優先順の数。
#define PRIORITIES 4
// タイマー0〜2の次に数える、V-Blank の番号。
#define VBLANK_COUNTER 3

// 例外の処理の、優先順の1つずつにつながる項目。
struct Handler {
    struct Handler *next;
    // `check` が0以外を返したときに、その値を渡して呼ばれる。
    void (*handle)(u32 result);
    u32 (*check)(void);
    u32 unused;
};

struct Chain {
    struct Handler *first;
    u32 unused;
};

struct Event {
    u32 class;
    u32 status;
    u32 spec;
    u32 mode;
    void (*function)(void);
    u32 unused[2];
};

struct Thread {
    u32 status;
    u32 unused;
    u32 r[32];
    u32 epc;
    u32 hi;
    u32 lo;
    u32 sr;
    u32 cause;
    u32 reserved[9];
};

struct Process {
    struct Thread *thread;
};

// 100h から並ぶ、管理表の場所と大きさ。
struct Table {
    void *address;
    u32 size;
};
#define TABLES ((struct Table *)0x80000100)
#define CHAINS ((struct Chain *)TABLES[0].address)
#define PROCESS ((struct Process *)TABLES[1].address)
#define THREADS ((struct Thread *)TABLES[2].address)
#define THREAD_COUNT (TABLES[2].size / sizeof(struct Thread))
#define EVENTS ((struct Event *)TABLES[4].address)
#define EVENT_COUNT (TABLES[4].size / sizeof(struct Event))

struct Device;

// 開いているファイル。使っていなければ、`status` が0。
struct File {
    u32 status;
    u32 port;
    void *address;
    u32 length;
    u32 position;
    u32 flags;
    u32 error;
    struct Device *device;
    u32 size;
    u32 lba;
    u32 number;
};

// メモリーカードの並び。先頭の1ブロックは目次で、ファイルは残りのブロックに入る。
#define CARD_SLOTS 2
#define CARD_SECTOR_SIZE 0x80
#define CARD_SECTORS 0x400
#define CARD_BLOCK_SIZE 0x2000
#define CARD_BLOCKS 15
#define CARD_BROKEN 20
// 壊れたセクターの代わりに使う、最初のセクター。
#define CARD_REPLACEMENTS 36
#define CARD_TEST_SECTOR 63
// 次のブロックが無い印。
#define LAST_BLOCK 0xFFFF

// やり取りの結果。イベントの番号を兼ねる。
enum { CARD_DONE = 0x0004, CARD_TIMEOUT = 0x0100, CARD_NEW = 0x2000, CARD_FAILED = 0x8000 };

// `_card_status` で返す値。
enum {
    CARD_STATUS_READY = 0x01,
    CARD_STATUS_READING = 0x02,
    CARD_STATUS_WRITING = 0x04,
    CARD_STATUS_CHECKING = 0x08,
    // どれかが立っていれば、動いている。
    CARD_STATUS_BUSY = 0x0E,
    CARD_STATUS_TIMEOUT = 0x11,
    CARD_STATUS_FAILED = 0x21,
};

// 続けて何セクターも使う仕事。
enum { CARD_JOB_NONE, CARD_JOB_CHECK, CARD_JOB_LOAD, CARD_JOB_READ, CARD_JOB_WRITE };

// 目次の、1ブロック分の項目。カードの中と同じ並び。
struct CardEntry {
    u32 state;
    u32 size;
    u16 next;
    char name[21];
    u8 unused;
};

struct CardSlot {
    // いまのセクター。`status` を書くと、次の V-Blank で始まる。
    volatile u32 status;
    u32 port;
    u32 sector;
    u8 *buffer;
    u32 accepts_new;
    u32 is_new;
    // 仕事と、その結果。
    volatile u32 job;
    u32 result;
    // 終わったことを、イベントで知らせない。
    u32 is_silent;
    // 次に読む、目次のセクター。
    u32 loading;
    // 読み書きしているファイルの写しと、残りのバイト数。途中で閉じられると、元の置き場は
    // 別のファイルに使われる。
    u32 file_number;
    u32 block;
    u32 position;
    u8 *target;
    u32 left;
    // 覚えている目次。
    u32 is_loaded;
    struct CardEntry entries[CARD_BLOCKS];
    u32 broken[CARD_BROKEN];
    u8 work[CARD_SECTOR_SIZE] __attribute__((aligned(4)));
};
extern struct CardSlot card_slots[CARD_SLOTS];

// 名前で探した結果。
struct FileEntry {
    char name[20];
    u32 attributes;
    u32 size;
    u32 next;
    u32 lba;
    u32 reserved;
};

// 装置と、その処理。無い処理は0。
struct Device {
    const char *name;
    u32 flags;
    u32 sector_size;
    const char *long_name;
    void (*init)(void);
    // `open` と `close` は、失敗したら0以外を返す。`erase` から先は、0を返す。
    // `read` と `write` は、-1 を返す。理由は、どれも `error` に入れる。
    u32 (*open)(struct File *file, const char *path, u32 mode);
    u32 (*transfer)(struct File *file, u32 command);
    u32 (*close)(struct File *file);
    u32 (*control)(struct File *file, u32 command, u32 argument);
    u32 (*read)(struct File *file, void *target, u32 length);
    u32 (*write)(struct File *file, const void *source, u32 length);
    u32 (*erase)(struct File *file, const char *path);
    u32 (*undelete)(struct File *file, const char *path);
    struct FileEntry *(*find_first)(struct File *file, const char *path, struct FileEntry *entry);
    struct FileEntry *(*find_next)(struct File *file, struct FileEntry *entry);
    u32 (*format)(struct File *file);
    u32 (*change_folder)(struct File *file, const char *path);
    u32 (*rename)(struct File *old, const char *old_path, struct File *new, const char *new_path);
    void (*remove)(void);
    u32 (*test)(struct File *file, const char *path);
};

// save_state で残すレジスタ。
struct State {
    void (*ra)(void);
    void *sp;
    u32 fp;
    u32 s[8];
    u32 gp;
};

struct Configuration {
    u32 threads;
    u32 events;
    u32 stack;
};
extern struct Configuration configuration;

// start.s
extern const u32 call_vectors[12];
extern const u32 exception_vector[4];
extern const u32 a_table[0xC0];
extern u32 b_table[];
extern u32 c_table[];
extern volatile u32 pad_clear_code;
extern char kernel_end[];
void __attribute__((noreturn)) return_from_exception(void);
void __attribute__((noreturn)) restore_state(const struct State *state, u32 result);
void __attribute__((noreturn)) system_error(void);
u32 enter_critical_section(void);
void exit_critical_section(void);
void switch_thread(struct Thread *thread);
void flush_cache(void);
void emit_character(u32 character);

// interrupt.c
int is_requested(u32 bits);
u32 enqueue(u32 priority, struct Handler *handler, u32 (*check)(void));
u32 enqueue_handler(u32 priority, struct Handler *handler);
struct Handler *dequeue_handler(u32 priority, struct Handler *handler);
u32 enqueue_root_counters(u32 priority);
u32 enqueue_syscall(u32 priority);
u32 enqueue_default_interrupt(u32 priority);
u32 set_counter_clear(u32 counter, u32 is_cleared);
struct State *reset_exit(void);
void init_interrupts(void);

// event.c
void deliver_event(u32 class, u32 spec);

// serial.c
void select_port(u32 port);
void release_port(void);
void send_byte(u32 value);
u32 receive_byte(void);
u32 exchange(u32 value);
int exchange_more(u32 value);

// pad.c
void set_pads_enabled(u32 is_enabled);

// card.c
int is_card_moving(void);
void leave_port(void);
void continue_card(void);
void advance_cards(void);
void accept_new_card(void);
u32 write_card(u32 port, u32 sector, const u8 *source);
int is_card_busy(const struct CardSlot *slot);
u32 wait_for_card(u32 slot);
void make_card_header(u8 *buffer);
u32 card_checksum(const u8 *sector);
u32 start_card_job(u32 port, u32 job, u32 is_silent);

// card_file.c
u32 open_card_file(struct File *file, const char *path, u32 mode);
u32 read_card_file(struct File *file, void *target, u32 length);
u32 write_card_file(struct File *file, const void *source, u32 length);
struct FileEntry *find_first_card_file(struct File *file, const char *path,
                                       struct FileEntry *entry);
struct FileEntry *find_next_card_file(struct File *file, struct FileEntry *entry);
u32 erase_card_file(struct File *file, const char *path);
u32 restore_card_file(struct File *file, const char *path);
u32 format_card(struct File *file);
u32 rename_card_file(struct File *old, const char *old_path, struct File *new,
                     const char *new_path);

// disc.c
void enqueue_disc(void);
u32 *borrow_sector(void);
u32 init_disc(void);
u32 open_disc_file(struct File *file, const char *path, u32 mode);
u32 close_disc_file(struct File *file);
u32 read_disc_file(struct File *file, void *target, u32 length);
struct FileEntry *find_first_disc_file(struct File *file, const char *path,
                                       struct FileEntry *entry);
struct FileEntry *find_next_disc_file(struct File *file, struct FileEntry *entry);
u32 change_disc_folder(struct File *file, const char *path);

// file.c
void init_files(void);
u32 open_file(const char *path, u32 mode);
u32 read_file(u32 number, void *target, u32 length);
u32 close_file(u32 number);

// load.c
// ROM に置いたままなので、メモリに写した部分からは、遠くまで届く呼び方をする。
void __attribute__((long_call)) boot_disc(void);

// system.c
void set_configuration(u32 events, u32 threads, u32 stack);

// memory.c
void init_kernel_memory(u32 *start, u32 size);
void *allocate_kernel_memory(u32 size);
void *clear_memory(void *target, int size);
void *memcpy(void *target, const void *source, int size);
void *memset(void *target, int value, int size);

// text.c
int text_length(const char *text);
int compare_text(const i8 *left, const i8 *right);
int compare_text_limited(const i8 *left, const i8 *right, int size);
char *append_text(char *target, const char *source);
char *copy_text(char *target, const char *source);
char *copy_text_limited(char *target, const char *source, int size);
const char *find_first(const char *text, u32 character);
u32 to_upper(u32 character);
u32 read_hex(const char **text);

// video.c
void send_video_control(u32 command);
