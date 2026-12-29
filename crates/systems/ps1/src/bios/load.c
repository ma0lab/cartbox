// 実行ファイルの読み込みと、ディスクからの起動。

#include "kernel.h"

#define ARGUMENT ((char *)0x80000180)
#define ARGUMENT_SIZE 0x80
#define PATH_SIZE 0x80

// 実行ファイルの、先頭の情報の 10h から。`execute` に渡す。
struct Program {
    void *start;
    u32 gp;
    void *target;
    u32 size;
    u32 data[2];
    u32 clear[2];
    u32 stack;
    u32 stack_offset;
    u32 saved[5];
};

u32 execute(struct Program *program, u32 first, u32 second);

static struct Program loaded;
static char boot_path[PATH_SIZE];
static u32 boot_stack;
static u32 boot_stack_offset;

static int starts_with(const char *text, const char *prefix) {
    while (*prefix)
        if (to_upper(*text++) != (u32)*prefix++)
            return 0;
    return 1;
}

static u32 load(const char *path, struct Program *program, u32 loads_body) {
    u32 file = open_file(path, 1);
    if (file == (u32)-1)
        return 0;
    char *header = (char *)borrow_sector();
    u32 is_loaded = read_file(file, header, SECTOR_SIZE) == SECTOR_SIZE &&
                    starts_with(header, "PS-X EXE");
    if (is_loaded) {
        memcpy(program, header + 0x10, sizeof(*program));
        if (loads_body) {
            u32 size = (program->size + SECTOR_SIZE - 1) & ~(SECTOR_SIZE - 1);
            is_loaded = !size || read_file(file, program->target, size) != (u32)-1;
            flush_cache();
        }
    }
    close_file(file);
    return is_loaded;
}

// A(41)
u32 load_information(const char *path, struct Program *program) {
    return load(path, program, 0);
}

// A(42)
u32 load_program(const char *path, struct Program *program) {
    return load(path, program, 1);
}

static void run(const char *path, u32 stack, u32 stack_offset) {
    exit_critical_section();
    if (!load(path, &loaded, 1))
        return;
    loaded.stack = stack;
    loaded.stack_offset = stack_offset;
    execute(&loaded, 1, 0);
}

// A(51)
void __attribute__((noreturn)) load_and_execute(const char *path, u32 stack, u32 stack_offset) {
    // 呼んだプログラムは上書きされるので、名前を写しておく。
    static char name[PATH_SIZE];
    u32 length = 0;
    int has_device = 0;
    int has_version = 0;
    for (; path[length] && length < PATH_SIZE - 3; length++) {
        name[length] = has_device ? to_upper(path[length]) : (u8)path[length];
        has_device |= path[length] == ':';
        has_version |= path[length] == ';';
    }
    name[length] = 0;
    if (!has_version)
        append_text(name, ";1");
    run(name, stack, stack_offset);
    // 戻ってきたら、はじめのプログラムに戻る。
    run(boot_path, boot_stack, boot_stack_offset);
    system_error();
}

static int is_line_end(char character) {
    return !character || character == '\r' || character == '\n';
}

static int is_space(char character) {
    return character == ' ' || character == '\t';
}

static const char *skip_spaces(const char *text) {
    while (is_space(*text))
        text++;
    return text;
}

// 「名前 = 値」の行なら、値の始まりを返す。
static const char *find_value(const char *line, const char *name) {
    if (!starts_with(line, name))
        return 0;
    line = skip_spaces(line + text_length(name));
    return *line == '=' ? skip_spaces(line + 1) : 0;
}

static void read_settings(const char *text, struct Configuration *settings) {
    while (*text) {
        const char *line = skip_spaces(text);
        const char *value;
        if ((value = find_value(line, "BOOT"))) {
            u32 length = 0;
            for (; !is_line_end(*value) && !is_space(*value) && length < PATH_SIZE - 1; value++)
                boot_path[length++] = *value;
            boot_path[length] = 0;
            // 残りは、ゲームに渡す文字。
            value = skip_spaces(value);
            for (length = 0; !is_line_end(*value) && length < ARGUMENT_SIZE - 1; value++)
                ARGUMENT[length++] = *value;
            ARGUMENT[length] = 0;
        } else if ((value = find_value(line, "TCB"))) {
            settings->threads = read_hex(&value);
        } else if ((value = find_value(line, "EVENT"))) {
            settings->events = read_hex(&value);
        } else if ((value = find_value(line, "STACK"))) {
            settings->stack = read_hex(&value);
        }
        while (!is_line_end(*text))
            text++;
        while (*text && is_line_end(*text))
            text++;
    }
}

// ディスクからゲームを始める。始められなければ戻る。
void boot_disc(void) {
    if (!init_disc())
        return;
    struct Configuration settings = {DEFAULT_THREADS, DEFAULT_EVENTS, DEFAULT_STACK};
    copy_text(boot_path, "cdrom:\\PSX.EXE;1");
    u32 file = open_file("cdrom:\\SYSTEM.CNF;1", 1);
    if (file != (u32)-1) {
        char *text = (char *)borrow_sector();
        clear_memory(text, SECTOR_SIZE);
        read_file(file, text, SECTOR_SIZE);
        close_file(file);
        // 1セクターいっぱいに書かれていても、最後で止まるようにする。
        text[SECTOR_SIZE - 1] = 0;
        read_settings(text, &settings);
    }
    set_configuration(settings.events, settings.threads, settings.stack);
    boot_stack = settings.stack;
    boot_stack_offset = 0;
    run(boot_path, boot_stack, boot_stack_offset);
}
