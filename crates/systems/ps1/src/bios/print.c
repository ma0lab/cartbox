// 開発用の画面へ、文字を出す機能。ふつうの本体と同じで、出した文字はどこにも表示されない。

#include "kernel.h"

#define MAX_DIGITS 12

// B(3D)
u32 put_character(u32 character) {
    return character;
}

static int print_text(const char *text, int length) {
    for (int index = 0; index < length; index++)
        emit_character((u8)text[index]);
    return length;
}

static int print_repeated(char character, int count) {
    for (int index = 0; index < count; index++)
        emit_character((u8)character);
    return count > 0 ? count : 0;
}

// B(3F)
void put_text(const char *text) {
    if (!text)
        text = "<NULL>";
    print_text(text, text_length(text));
}

// B(3E)
char *get_line(char *target) {
    *target = 0;
    return target;
}

struct Format {
    int is_left;
    int is_zero_filled;
    int has_prefix;
    char plus;
    int width;
    // 決まっていなければ負。
    int precision;
};

// `prefix` を付け、決まった幅にして出す。`zeros` は、数の前に足す0の数。
static int print_field(const struct Format *format, const char *prefix, int zeros,
                       const char *text, int length) {
    int prefix_length = text_length(prefix);
    int space = format->width - prefix_length - zeros - length;
    int count = 0;
    if (format->is_zero_filled && !format->is_left && space > 0) {
        zeros += space;
        space = 0;
    }
    if (!format->is_left)
        count += print_repeated(' ', space);
    count += print_text(prefix, prefix_length);
    count += print_repeated('0', zeros);
    count += print_text(text, length);
    if (format->is_left)
        count += print_repeated(' ', space);
    return count;
}

static int print_number(const struct Format *format, const char *prefix, u32 value, u32 base,
                        int is_upper) {
    char digits[MAX_DIGITS];
    int start = MAX_DIGITS;
    do {
        u32 digit = value % base;
        digits[--start] = digit < 10 ? '0' + digit : (is_upper ? 'A' : 'a') + digit - 10;
        value /= base;
    } while (value);
    int length = MAX_DIGITS - start;
    int zeros = format->precision > length ? format->precision - length : 0;
    return print_field(format, prefix, zeros, digits + start, length);
}

static int parse_width(const char **text, const u32 **arguments) {
    if (**text == '*') {
        (*text)++;
        return *(*arguments)++;
    }
    int width = 0;
    for (; **text >= '0' && **text <= '9'; (*text)++)
        width = width * 10 + **text - '0';
    return width;
}

static struct Format parse_format(const char **text, const u32 **arguments) {
    struct Format format = {0, 0, 0, 0, 0, -1};
    for (;; (*text)++) {
        if (**text == '-')
            format.is_left = 1;
        else if (**text == '0')
            format.is_zero_filled = 1;
        else if (**text == '#')
            format.has_prefix = 1;
        else if (**text == '+' || (**text == ' ' && !format.plus))
            format.plus = **text;
        else
            break;
    }
    format.width = parse_width(text, arguments);
    if (format.width < 0) {
        format.is_left = 1;
        format.width = -format.width;
    }
    if (**text == '.') {
        (*text)++;
        format.precision = parse_width(text, arguments);
    }
    return format;
}

// A(3F)
int print(const char *text, ...) {
    __builtin_va_list list;
    __builtin_va_start(list, text);
    // 引数は、4つ目までも含めて、スタックに順に並んでいる。
    const u32 *arguments = (const u32 *)list;
    int count = 0;
    for (; *text; text++) {
        if (*text != '%') {
            count += print_repeated(*text, 1);
            continue;
        }
        text++;
        struct Format format = parse_format(&text, &arguments);
        int is_half = 0;
        for (; *text == 'h' || *text == 'l' || *text == 'L'; text++)
            is_half = *text == 'h';
        if (!*text)
            break;
        if (*text == '%') {
            count += print_repeated('%', 1);
            continue;
        }
        u32 value = *arguments++;
        if (is_half && *text != 'n' && *text != 's')
            value = (int)(short)value;
        int is_upper = *text == 'X';
        switch (*text) {
        case 'c': {
            char character = value;
            count += print_field(&format, "", 0, &character, 1);
            break;
        }
        case 's': {
            const char *string = value ? (const char *)value : "<NULL>";
            int length = text_length(string);
            if (format.precision >= 0 && format.precision < length)
                length = format.precision;
            count += print_field(&format, "", 0, string, length);
            break;
        }
        case 'i':
        case 'd':
        case 'D': {
            char sign[2] = {(int)value < 0 ? '-' : format.plus, 0};
            count += print_number(&format, sign, (int)value < 0 ? -value : value, 10, 0);
            break;
        }
        case 'u':
        case 'U':
            count += print_number(&format, "", value, 10, 0);
            break;
        case 'o':
        case 'O':
            count += print_number(&format, format.has_prefix && value ? "0" : "", value, 8, 0);
            break;
        case 'p':
        case 'x':
        case 'X': {
            const char *prefix = is_upper ? "0X" : "0x";
            count += print_number(&format, format.has_prefix && value ? prefix : "", value, 16,
                                  is_upper);
            break;
        }
        case 'n':
            if (is_half)
                *(u16 *)value = count;
            else
                *(u32 *)value = count;
            break;
        default:
            count += print_repeated(*text, 1);
        }
    }
    __builtin_va_end(list);
    return count;
}
