// 文字列と数の機能。
//
// 戻り値は、資料に「不具合」と書かれている動きのまま、同じにしてある。

#include "kernel.h"

#define TOKEN_SIZE 0x100
#define NOT_A_DIGIT 9999999

static char token_text[TOKEN_SIZE];
static char *next_text;

// A(1B)
int text_length(const char *text) {
    int length = 0;
    if (text)
        while (text[length])
            length++;
    return length;
}

// A(19)
char *copy_text(char *target, const char *source) {
    if (!target || !source)
        return 0;
    char *to = target;
    while ((*to++ = *source++))
        ;
    return target;
}

// A(1A)
char *copy_text_limited(char *target, const char *source, int size) {
    if (!target || !source)
        return 0;
    for (int index = 0; index < size; index++) {
        target[index] = *source;
        if (*source)
            source++;
    }
    return target;
}

// A(15)
char *append_text(char *target, const char *source) {
    if (!target || !source)
        return 0;
    copy_text(target + text_length(target), source);
    return target;
}

// A(16)
char *append_text_limited(char *target, const char *source, int size) {
    if (!target || !source)
        return 0;
    char *to = target + text_length(target);
    for (; size > 0 && *source; size--)
        *to++ = *source++;
    *to = 0;
    return target;
}

// 片方か両方が無いときの結果。
static int compare_missing(const i8 *left, const i8 *right) {
    return (left != 0) - (right != 0);
}

// A(17)
int compare_text(const i8 *left, const i8 *right) {
    if (!left || !right)
        return compare_missing(left, right);
    for (; *left == *right; left++, right++)
        if (!*left)
            return 0;
    return *left - *right;
}

// A(18)
int compare_text_limited(const i8 *left, const i8 *right, int size) {
    if (!left || !right)
        return compare_missing(left, right);
    for (; size > 0; size--, left++, right++) {
        if (*left != *right)
            return *left - *right;
        if (!*left)
            return 0;
    }
    return 0;
}

// A(1C)・A(1E)
const char *find_first(const char *text, u32 character) {
    if (!text)
        return 0;
    for (;; text++) {
        if (*text == (char)character)
            return text;
        if (!*text)
            return 0;
    }
}

// A(1D)・A(1F)
const char *find_last(const char *text, u32 character) {
    const char *found = 0;
    if (!text)
        return 0;
    for (;; text++) {
        if (*text == (char)character)
            found = text;
        if (!*text)
            return found;
    }
}

static int is_listed(char character, const char *list) {
    for (; *list; list++)
        if (*list == character)
            return 1;
    return 0;
}

// A(21)
int count_listed(const char *text, const char *list) {
    int count = 0;
    while (text[count] && is_listed(text[count], list))
        count++;
    return count;
}

// A(22)
int count_unlisted(const char *text, const char *list) {
    int count = 0;
    while (text[count] && !is_listed(text[count], list))
        count++;
    return count;
}

// A(20)
const char *find_any(const char *text, const char *list) {
    const char *place = text + count_unlisted(text, list);
    if (*place)
        return place;
    // 見つからないときに0を返すのは、空の文字列だけ。
    return *text ? text : 0;
}

// A(23)
char *next_token(const char *text, const char *list) {
    if (text) {
        copy_text_limited(token_text, text, TOKEN_SIZE - 1);
        next_text = token_text;
    }
    if (!next_text || !*next_text)
        return 0;
    char *token = next_text;
    char *end = token + count_unlisted(token, list);
    if (*end)
        *end++ = 0;
    // 区切りが続くのを飛ばすのは、区切りの文字が1種類のときだけ。
    if (text_length(list) == 1)
        end += count_listed(end, list);
    next_text = end;
    return token;
}

// A(24)
const char *find_text(const char *text, const char *target) {
    if (!text || !target)
        return 0;
    while (*text) {
        const char *start = text;
        int count = 0;
        while (target[count] && *text == target[count]) {
            text++;
            count++;
        }
        if (!target[count])
            return start;
        // 途中まで同じだったときは、違った文字から続ける。
        if (!count)
            text++;
    }
    return 0;
}

// A(25)
u32 to_upper(u32 character) {
    character &= 0xFF;
    return character >= 'a' && character <= 'z' ? character - 0x20 : character;
}

// A(26)
u32 to_lower(u32 character) {
    character &= 0xFF;
    return character >= 'A' && character <= 'Z' ? character + 0x20 : character;
}

// A(0A)
u32 to_digit(u32 character) {
    character = to_upper(character);
    if (character >= '0' && character <= '9')
        return character - '0';
    if (character >= 'A' && character <= 'Z')
        return character - 'A' + 10;
    return NOT_A_DIGIT;
}

// A(0E)・A(0F)
int absolute(int value) {
    return value < 0 ? -value : value;
}

enum { BINARY = 2, OCTAL = 8, DECIMAL = 10, HEX = 16, MAX_BASE = 36 };

// 16進数を読み、`text` をその後ろへ進める。
u32 read_hex(const char **text) {
    u32 value = 0;
    for (; to_digit(**text) < HEX; (*text)++)
        value = value << 4 | to_digit(**text);
    return value;
}

// `octal` は、8進数の印の文字。
static u32 parse(const char *text, const char **end, u32 base, char octal, int is_signed) {
    if (!text)
        return 0;
    while ((*text >= 9 && *text <= 13) || *text == ' ')
        text++;
    int is_negative = is_signed && *text == '-';
    if (is_negative)
        text++;
    if (base < BINARY || base > MAX_BASE)
        base = DECIMAL;
    if (*text == '0' && to_lower(text[1]) == 'b') {
        base = BINARY;
        text += 2;
    } else if (*text == '0' && to_lower(text[1]) == 'x') {
        base = HEX;
        text += 2;
    } else if (to_lower(*text) == (u8)octal) {
        base = OCTAL;
        text++;
    }
    u32 result = 0;
    for (; to_digit(*text) < base; text++)
        result = result * base + to_digit(*text);
    if (end)
        *end = text;
    return is_negative ? -result : result;
}

// A(0C)
u32 text_to_unsigned(const char *text, const char **end, u32 base) {
    return parse(text, end, base, 'o', 0);
}

// A(0D)
u32 text_to_signed(const char *text, const char **end, u32 base) {
    return parse(text, end, base, 'o', 1);
}

// A(10)・A(11)
u32 text_to_integer(const char *text) {
    return parse(text, 0, DECIMAL, '0', 1);
}

// A(12)
const char *text_to_integer_end(const char *text, u32 *value) {
    const char *end = text;
    *value = text_to_signed(text, &end, DECIMAL);
    return end;
}
