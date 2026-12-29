// ファイルの機能と、装置の一覧。装置ごとの処理は、一覧に入っている関数を呼ぶ。

#include "kernel.h"

#define FILES 16
#define DEVICES 10

#define FLAG_TERMINAL 2
// 文字の入出力の装置に、書くことを頼む番号。
#define TRANSFER_WRITE 2

static struct File files[FILES];
static struct Device devices[DEVICES];
static u32 last_error;
// 名前で探す機能が、続きを探す装置。
static struct Device *searched_device;

static u32 fail(u32 error) {
    last_error = error;
    return -1;
}

// 「名前と番号:」の装置を探し、`path` をその後ろへ進める。
static struct Device *find_device(const char **path, u32 *port) {
    for (u32 index = 0; index < DEVICES; index++) {
        const char *name = devices[index].name;
        if (!name)
            continue;
        const char *next = *path;
        while (*name && *name == *next) {
            name++;
            next++;
        }
        if (*name)
            continue;
        u32 value = read_hex(&next);
        if (*next != ':')
            continue;
        *path = next + 1;
        *port = value;
        return &devices[index];
    }
    fail(ERROR_UNKNOWN_DEVICE);
    return 0;
}

// 空いている置き場に、`path` の装置を入れる。
static struct File *prepare_file(const char **path) {
    u32 port;
    struct Device *device = find_device(path, &port);
    if (!device)
        return 0;
    for (u32 index = 0; index < FILES; index++) {
        struct File *file = &files[index];
        if (file->status)
            continue;
        clear_memory(file, sizeof(*file));
        file->port = port;
        file->flags = device->flags;
        file->device = device;
        file->number = index;
        return file;
    }
    fail(ERROR_TOO_MANY_FILES);
    return 0;
}

static struct File *find_open_file(u32 number) {
    if (number < FILES && files[number].status)
        return &files[number];
    fail(ERROR_NOT_OPEN);
    return 0;
}

// A(00)・B(32)
u32 open_file(const char *path, u32 mode) {
    struct File *file = prepare_file(&path);
    if (!file)
        return -1;
    file->status = mode;
    if (file->device->open && file->device->open(file, path, mode)) {
        file->status = 0;
        return fail(file->error);
    }
    return file->number;
}

// A(01)・B(33)
u32 seek_file(u32 number, u32 offset, u32 origin) {
    struct File *file = find_open_file(number);
    if (!file)
        return -1;
    if (origin > 1) {
        file->error = ERROR_INVALID;
        return fail(ERROR_INVALID);
    }
    file->position = origin ? file->position + offset : offset;
    return file->position;
}

// A(02)・B(34)
u32 read_file(u32 number, void *target, u32 length) {
    struct File *file = find_open_file(number);
    if (!file)
        return -1;
    // 文字を入れる装置は無い。
    u32 count = file->device->read ? file->device->read(file, target, length) : 0;
    return count == (u32)-1 ? fail(file->error) : count;
}

// A(03)・B(35)
u32 write_file(u32 number, const void *source, u32 length) {
    struct File *file = find_open_file(number);
    if (!file)
        return -1;
    u32 count = 0;
    if (file->device->write) {
        count = file->device->write(file, source, length);
    } else if (file->device->transfer) {
        file->address = (void *)source;
        file->length = length;
        count = file->device->transfer(file, TRANSFER_WRITE);
    }
    return count == (u32)-1 ? fail(file->error) : count;
}

// A(04)・B(36)
u32 close_file(u32 number) {
    struct File *file = find_open_file(number);
    if (!file)
        return -1;
    u32 has_failed = file->device->close && file->device->close(file);
    file->status = 0;
    return has_failed ? fail(file->error) : number;
}

// A(05)・B(37)
u32 control_file(u32 number, u32 command, u32 argument) {
    struct File *file = find_open_file(number);
    if (!file)
        return -1;
    if (!file->device->control)
        return fail(ERROR_INVALID);
    return file->device->control(file, command, argument);
}

// A(07)・B(39)
u32 is_terminal(u32 number) {
    struct File *file = find_open_file(number);
    return file ? file->flags & FLAG_TERMINAL : 0;
}

// A(08)・B(3A)
int read_file_character(u32 number) {
    i8 character;
    return read_file(number, &character, 1) == 1 ? character : -1;
}

// A(09)・B(3B)
u32 write_file_character(u32 character, u32 number) {
    u8 value = character;
    return write_file(number, &value, 1);
}

// 装置の機能を、名前を渡して呼ぶ。
static u32 run_on_path(struct File *file, u32 (*function)(struct File *, const char *),
                       const char *path) {
    if (!function) {
        fail(ERROR_INVALID);
        return 0;
    }
    if (function(file, path))
        return 1;
    fail(file->error);
    return 0;
}

// B(40)
u32 change_folder(const char *path) {
    struct File *file = prepare_file(&path);
    return file ? run_on_path(file, file->device->change_folder, path) : 0;
}

// B(41)
u32 format_device(const char *path) {
    struct File *file = prepare_file(&path);
    // 名前は渡さないが、形は同じ。
    return file ? run_on_path(file, (void *)file->device->format, path) : 0;
}

// B(44)
u32 rename_file(const char *old_path, const char *new_path) {
    struct File *old = prepare_file(&old_path);
    if (!old)
        return 0;
    // もう1つ借りる間、使用中にしておく。
    old->status = 1;
    struct File *new = prepare_file(&new_path);
    old->status = 0;
    if (!new)
        return 0;
    if (new->device != old->device || new->port != old->port) {
        fail(ERROR_OTHER_DEVICE);
        return 0;
    }
    if (!old->device->rename) {
        fail(ERROR_INVALID);
        return 0;
    }
    if (old->device->rename(old, old_path, new, new_path))
        return 1;
    fail(old->error);
    return 0;
}

// B(45)
u32 erase_file(const char *path) {
    struct File *file = prepare_file(&path);
    return file ? run_on_path(file, file->device->erase, path) : 0;
}

// B(46)
u32 restore_file(const char *path) {
    struct File *file = prepare_file(&path);
    return file ? run_on_path(file, file->device->undelete, path) : 0;
}

// B(42)
struct FileEntry *find_first_file(const char *path, struct FileEntry *entry) {
    struct File *file = prepare_file(&path);
    if (!file || !file->device->find_first)
        return 0;
    searched_device = file->device;
    return file->device->find_first(file, path, entry);
}

// B(43)
struct FileEntry *find_next_file(struct FileEntry *entry) {
    if (!searched_device || !searched_device->find_next)
        return 0;
    return searched_device->find_next(0, entry);
}

// B(47)
u32 add_device(const struct Device *device) {
    for (u32 index = 0; index < DEVICES; index++) {
        if (devices[index].name)
            continue;
        memcpy(&devices[index], device, sizeof(*device));
        flush_cache();
        if (device->init)
            device->init();
        return 1;
    }
    return 0;
}

// B(48)
u32 remove_device(const char *name) {
    for (u32 index = 0; index < DEVICES; index++) {
        struct Device *device = &devices[index];
        if (!device->name || compare_text((const i8 *)device->name, (const i8 *)name))
            continue;
        if (device->remove)
            device->remove();
        device->name = 0;
        return 1;
    }
    return 0;
}

// B(54)
u32 get_last_error(void) {
    return last_error;
}

// B(55)
u32 get_file_error(u32 number) {
    return number < FILES && files[number].status ? files[number].error : (u32)-1;
}

// B(59)
u32 test_device(const char *path) {
    u32 port;
    struct Device *device = find_device(&path, &port);
    return device && device->test ? device->test(0, path) : 0;
}

static u32 write_console(struct File *file, u32 command) {
    if (command != TRANSFER_WRITE)
        return 0;
    const u8 *text = file->address;
    for (u32 index = 0; index < file->length; index++)
        emit_character(text[index]);
    return file->length;
}

// 起動したときからある装置を入れる。
void init_files(void) {
    static const struct Device console = {
        .name = "tty",
        .flags = 1,
        .sector_size = 1,
        .long_name = "CONSOLE",
        .transfer = write_console,
    };
    static const struct Device disc = {
        .name = "cdrom",
        .flags = 0x14,
        .sector_size = SECTOR_SIZE,
        .long_name = "CD-ROM",
        .open = open_disc_file,
        .close = close_disc_file,
        .read = read_disc_file,
        .find_first = find_first_disc_file,
        .find_next = find_next_disc_file,
        .change_folder = change_disc_folder,
    };
    static const struct Device card = {
        .name = "bu",
        .flags = 0x14,
        .sector_size = CARD_SECTOR_SIZE,
        .long_name = "MEMORY CARD",
        .open = open_card_file,
        .read = read_card_file,
        .write = write_card_file,
        .erase = erase_card_file,
        .undelete = restore_card_file,
        .find_first = find_first_card_file,
        .find_next = find_next_card_file,
        .format = format_card,
        .rename = rename_card_file,
    };
    TABLES[8].address = files;
    TABLES[8].size = sizeof(files);
    TABLES[10].address = devices;
    TABLES[10].size = sizeof(devices);
    clear_memory(files, sizeof(files));
    clear_memory(devices, sizeof(devices));
    add_device(&console);
    add_device(&disc);
    add_device(&card);
    // 0番は文字の入力、1番は文字の出力。
    open_file("tty00:", 1);
    open_file("tty00:", 2);
}
