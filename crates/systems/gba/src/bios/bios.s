@ GBA の互換BIOS。
@
@ 公開されている資料（GBATEK）と、テストROMの答えだけを元に書いた。
@ 組み立て方: tools/build-gba-bios.sh（結果は bios.bin）。
@
@ 次の番地と値は、ソフトから見えるので、動かさない。
@   0E4h  起動のあとに、BIOS を読むと見える値
@   128h  割り込みの処理
@   144h  割り込みのあとに、BIOS を読むと見える値
@   170h  機能からの戻り先（ArcTan2 の R3 に残る。割り込みの戻り先にもなる）
@   190h  機能を呼んだあとに、BIOS を読むと見える値
@   1B4h  止まる命令の次（割り込みの戻り先になる）
@
@ 機能は、システムモードで動く。R2・R11・R12・R14 は、呼び出し口が元に戻す。
@ R0・R1・R3 は、機能が自由に変えてよい。

        .syntax unified
        .cpu    arm7tdmi
        .arm
        .text

        .equ    IO, 0x04000000
        .equ    IME, 0x208
        .equ    POSTFLG, 0x300
        .equ    HALTCNT, 0x301
        @ 0300_7FF8 などは、IO の少し手前にも見える（0300_0000 からの32KBの繰り返し）。
        .equ    WAIT_FLAGS, -8
        .equ    RESET_FLAG, -6
        .equ    IRQ_HANDLER, -4

@ R0 から \length バイトのどちらかの端が、BIOS の中なら、\target へ移る。R12 を壊す。
        .macro  reject_bios length, target
        tst     r0, #0x0E000000
        addne   r12, r0, \length
        tstne   r12, #0x0E000000
        beq     \target
        .endm

@ \out = \x × \y（小数14ビット）
        .macro  mul14 out, x, y
        mul     \out, \x, \y
        mov     \out, \out, asr #14
        .endm

base:
        b       boot
        b       ignore_exception        @ 未定義命令
        b       swi_entry
        b       ignore_exception        @ 命令の読み込みの失敗（起きない）
        b       ignore_exception        @ 読み書きの失敗（起きない）
        b       ignore_exception        @ 使わない
        b       irq_entry
        subs    pc, lr, #4              @ FIQ（起きない）

@ 00h: ソフトを最初から動かす。
soft_reset:
        mov     r12, #IO
        strb    r12, [r12, #IME]
        ldrb    r5, [r12, #RESET_FLAG]
        mov     r0, #0
        sub     r1, r12, #0x200
1:      str     r0, [r1], #4
        cmp     r1, r12
        blo     1b
        adr     r3, 2f
        b       set_stacks
2:      cmp     r5, #0
        moveq   lr, #0x08000000
        movne   lr, #0x02000000
        mov     r0, #0
        mov     r1, #0
        mov     r2, #0
        mov     r3, #0
        mov     r4, #0
        mov     r5, #0
        mov     r6, #0
        mov     r7, #0
        mov     r8, #0
        mov     r9, #0
        mov     r10, #0
        mov     r11, #0
        mov     r12, #0
        b       enter_software

        .org    0xDC
enter_software:
        bx      lr

@ モードごとのスタックを決めて、システムモードで R3 へ戻る。
set_stacks:
        mov     r0, #0xD3               @ スーパーバイザー
        msr     cpsr_fc, r0             @ 0E4h
        ldr     sp, =0x03007FE0
        mov     lr, #0
        msr     spsr_fc, lr
        mov     r0, #0xD2               @ IRQ
        msr     cpsr_fc, r0
        ldr     sp, =0x03007FA0
        mov     lr, #0
        msr     spsr_fc, lr
        mov     r0, #0x1F               @ システム
        msr     cpsr_fc, r0
        ldr     sp, =0x03007F00
        bx      r3
        .ltorg

        .org    0x128
irq_entry:
        stmfd   sp!, {r0-r3, r12, lr}
        mov     r0, #IO
        add     lr, pc, #0
        ldr     pc, [r0, #IRQ_HANDLER]
        ldmfd   sp!, {r0-r3, r12, lr}
        subs    pc, lr, #4

@ 機能の番号は、SWI 命令の中にある。Thumb と ARM のどちらでも、戻り先の2つ前の番地。
        .org    0x140
swi_entry:
        stmfd   sp!, {r11, r12, lr}
        ldrb    r12, [lr, #-2]          @ 144h
        mrs     r11, spsr
        stmfd   sp!, {r11}
        and     r11, r11, #0x80         @ 割り込みを受け付けるかは、呼んだ側に合わせる
        orr     r11, r11, #0x1F
        msr     cpsr_c, r11
        stmfd   sp!, {r2, lr}
        adr     r11, functions
        ldr     r12, [r11, r12, lsl #2]
        mov     lr, pc
        bx      r12
        ldmfd   sp!, {r2, lr}           @ 170h
        mov     r12, #0xD3
        msr     cpsr_c, r12
        ldmfd   sp!, {r11}
        msr     spsr_fc, r11
        ldmfd   sp!, {r11, r12, lr}
        movs    pc, lr
        .word   0
        .word   0xE3A02004              @ 190h

ignore_exception:
        movs    pc, lr

@ 02h: 割り込みの要求が来るまで止まる。
        .org    0x1A0
halt:
        mov     r2, #0
        b       custom_halt

@ 03h: 画面と音も止めて待つ。
stop:
        mov     r2, #0x80

@ 27h: R2 の値で止まる。
custom_halt:
        mov     r12, #IO
        strb    r2, [r12, #HALTCNT]
        bx      lr                      @ 1B4h

@ 番号の無い機能は、何もしないで戻る。
        .org    0x200
functions:
        .irp    name, soft_reset, register_ram_reset, halt, stop
        .word   \name - base
        .endr
        .irp    name, intr_wait, vblank_intr_wait, div, div_arm
        .word   \name - base
        .endr
        .irp    name, sqrt, arctan, arctan2, cpu_set
        .word   \name - base
        .endr
        .irp    name, cpu_fast_set, get_bios_checksum, bg_affine_set, obj_affine_set
        .word   \name - base
        .endr
        .irp    name, bit_unpack, lz77_8bit, lz77_16bit, huffman
        .word   \name - base
        .endr
        .irp    name, run_length_8bit, run_length_16bit, diff8_8bit, diff8_16bit
        .word   \name - base
        .endr
        .irp    name, diff16, sound_bias
        .word   \name - base
        .endr
        .irp    name, music_init, music_mode, music_main, music_vsync
        .word   \name - base
        .endr
        .irp    name, music_clear, midi_key_to_freq
        .word   \name - base
        .endr
        .rept   5                       @ 20h〜24h: 音楽の再生。中身は公開されていない
        .word   nothing - base
        .endr
        .irp    name, multi_boot, boot, custom_halt, music_vsync_off, music_vsync_on
        .word   \name - base
        .endr
        .rept   256 - 0x2A              @ 2Ah も音楽の再生で、中身は公開されていない
        .word   nothing - base
        .endr

nothing:
        bx      lr

@ 電源を入れたとき。26h でも呼ばれる。
boot:
        mov     r0, #0xD3
        msr     cpsr_fc, r0
        mov     r12, #IO
        strb    r12, [r12, #IME]
        ldr     sp, =0x03007FE0
        mov     r0, #0xFF
        bl      register_ram_reset
        mov     r12, #IO
        mov     r0, #1
        strb    r0, [r12, #POSTFLG]
        mov     r0, #0
        strb    r0, [r12, #RESET_FLAG]
        b       soft_reset

@ R4 に \flag のビットがあれば、\start から \length バイトのメモリを0にする。
        .macro  clear_area flag, start, length
        tst     r4, \flag
        movne   r0, \start
        movne   r1, \length
        blne    clear
        .endm

@ レジスタの \start から \length バイトを0にする。R5 は IO。
        .macro  clear_registers start, length
        add     r0, r5, \start
        mov     r1, \length
        bl      clear_words
        .endm

@ 01h: R0 のビットごとに、メモリとレジスタを最初の状態に戻す。
register_ram_reset:
        stmfd   sp!, {r4-r10, lr}
        mov     r4, r0
        mov     r5, #IO
        mov     r6, #0
        mov     r0, #0x80               @ 画面は、いつも白くする
        strh    r0, [r5]

        clear_area #0x01, #0x02000000, #0x40000
        clear_area #0x02, #0x03000000, #0x7E00
        clear_area #0x04, #0x05000000, #0x400
        clear_area #0x08, #0x06000000, #0x18000
        clear_area #0x10, #0x07000000, #0x400

        tst     r4, #0x80
        beq     1f
        clear_registers #0x04, #0x54    @ 画面
        mov     r1, #0x100              @ 拡大も回転もしない
        strh    r1, [r5, #0x20]
        strh    r1, [r5, #0x26]
        strh    r1, [r5, #0x30]
        strh    r1, [r5, #0x36]
        clear_registers #0xB0, #0x30    @ DMA
        clear_registers #0x100, #0x10   @ タイマー
        mvn     r1, #0                  @ 割り込み。出ている要求も消す
        mov     r1, r1, lsl #16
        str     r1, [r5, #0x200]!
        str     r6, [r5, #0x04]
        str     r6, [r5, #0x08]
        mov     r5, #IO
1:
        tst     r4, #0x20
        beq     1f
        clear_registers #0x120, #0x0C   @ 通信
        mov     r1, #0x8000
        str     r1, [r5, #0x134]
        str     r6, [r5, #0x140]
        clear_registers #0x150, #0x0C
1:
        tst     r4, #0x40
        beq     1f
        mov     r1, #0x80               @ 音。波形のメモリは、2組を切り替えて消す
        str     r1, [r5, #0x84]
        mov     r2, #0x40
2:      strh    r2, [r5, #0x70]
        clear_registers #0x90, #0x10
        subs    r2, r2, #0x40
        beq     2b
        clear_registers #0x60, #0x28
        mov     r1, #0x200
        strh    r1, [r5, #0x88]
1:
        ldmfd   sp!, {r4-r10, lr}
        bx      lr

@ R0 から R1 バイト（32の倍数）を0にする。R3・R7〜R10・R12 も使う。
clear:
        add     r1, r0, r1
        mov     r2, #0
        mov     r3, #0
        mov     r7, #0
        mov     r8, #0
        mov     r9, #0
        mov     r10, #0
        mov     r12, #0
1:      stmia   r0!, {r2, r3, r6-r10, r12}
        cmp     r0, r1
        blo     1b
        bx      lr

@ R0 から R1 バイト（4の倍数）を、1ワードずつ0にする。R6 は0。
clear_words:
        str     r6, [r0], #4
        subs    r1, r1, #4
        bne     clear_words
        bx      lr

@ 05h: 次の V-Blank の割り込みを待つ。
vblank_intr_wait:
        mov     r0, #1
        mov     r1, #1

@ 04h: R1 の割り込みのどれかを待つ。R0 が0なら、もう来ていれば、待たずに戻る。
@ ソフトの割り込みの処理が、来たものを WAIT_FLAGS に足す。
intr_wait:
        stmfd   sp!, {r4, lr}
        mov     r4, r0
        mov     r12, #IO
        bl      take_wait_flags
        beq     1f
        cmp     r4, #0
        beq     2f
1:      mov     r3, #0
        strb    r3, [r12, #HALTCNT]     @ IME=0 のまま眠る。眠る直前の割り込みも、取りこぼさない
        mov     r3, #1
        strb    r3, [r12, #IME]         @ ここで割り込みを受け付ける
        bl      take_wait_flags         @ IME=0 に戻すまでの命令を減らすと、受け付けられなくなる
        beq     1b
2:      mov     r3, #1
        strb    r3, [r12, #IME]
        ldmfd   sp!, {r4, lr}
        bx      lr

@ WAIT_FLAGS から、R1 のビットを取って消す。1つも無ければ、Z が立つ。IME は0になる。
take_wait_flags:
        mov     r3, #0
        strb    r3, [r12, #IME]
        ldrh    r2, [r12, #WAIT_FLAGS]
        ands    r0, r2, r1
        bicne   r2, r2, r1
        strhne  r2, [r12, #WAIT_FLAGS]
        bx      lr

@ 07h: R1 / R0
div_arm:
        mov     r3, r0
        mov     r0, r1
        mov     r1, r3

@ 06h: R0 / R1。R0=商、R1=余り、R3=商の絶対値。R2 を壊す。
@ 0で割ると、R0=±1、R1=元の値、R3=1。
div:
        cmp     r1, #0
        beq     3f
        stmfd   sp!, {r4, r5}
        eor     r4, r0, r1              @ 商の符号
        mov     r5, r0                  @ 余りの符号
        cmp     r1, #0
        rsbmi   r1, r1, #0
        cmp     r0, #0
        rsbmi   r0, r0, #0
        mov     r2, r1
1:      cmp     r2, r0, lsr #1          @ 割る数を、桁がそろうまで大きくする
        movls   r2, r2, lsl #1
        blo     1b
        mov     r3, #0
2:      cmp     r0, r2                  @ 上の桁から引いていく
        adc     r3, r3, r3
        subcs   r0, r0, r2
        teq     r2, r1
        movne   r2, r2, lsr #1
        bne     2b
        mov     r1, r0
        mov     r0, r3
        cmp     r4, #0
        rsbmi   r0, r0, #0
        cmp     r5, #0
        rsbmi   r1, r1, #0
        ldmfd   sp!, {r4, r5}
        bx      lr
3:      mov     r1, r0
        mov     r3, #1
        cmp     r0, #0
        movge   r0, #1
        mvnlt   r0, #0
        bx      lr

@ 08h: R0 の平方根。小数は切り捨てる。
sqrt:
        mov     r1, #0
        mov     r3, #0x40000000
1:      add     r12, r1, r3
        mov     r1, r1, lsr #1
        cmp     r0, r12
        subcs   r0, r0, r12
        addcs   r1, r1, r3
        movs    r3, r3, lsr #2
        bne     1b
        mov     r0, r1
        bx      lr

@ 09h: R0（小数14ビット）の逆正接。4000h が π/2。
@ R1 と R3 に、途中の値が残る。
arctan:
        mul14   r1, r0, r0
        rsb     r1, r1, #0
        adr     r2, arctan_factors
        mov     r3, #0xA9
1:      ldr     r12, [r2], #4
        mul     r3, r1, r3
        cmp     r12, #0xA000
        add     r3, r12, r3, asr #14
        blo     1b
        mul     r0, r3, r0
        mov     r0, r0, asr #16
        bx      lr
arctan_factors:
        .word   0x390, 0x91C, 0xFB6, 0x16AA, 0x2081, 0x3651, 0xA2F9

@ 0Ah: X=R0、Y=R1 の向き。10000h が1周。
arctan2:
        stmfd   sp!, {r4-r6, lr}
        cmp     r1, #0
        bne     1f
        cmp     r0, #0                  @ 横の軸の上
        movge   r0, #0
        movlt   r0, #0x8000
        b       5f
1:      cmp     r0, #0
        bne     2f
        cmp     r1, #0                  @ 縦の軸の上
        movge   r0, #0x4000
        movlt   r0, #0xC000
        b       5f
2:      mov     r4, r0
        mov     r5, r1
        movs    r2, r0
        rsbmi   r2, r2, #0
        movs    r3, r1
        rsbmi   r3, r3, #0
        cmp     r2, r3
        blo     3f
        mov     r0, r5, lsl #14         @ 横に近い: Y / X
        mov     r1, r4
        bl      div
        bl      arctan
        cmp     r4, #0
        addlt   r0, r0, #0x8000
        b       4f
3:      mov     r0, r4, lsl #14         @ 縦に近い: X / Y
        mov     r1, r5
        bl      div
        bl      arctan
        cmp     r5, #0
        rsbge   r0, r0, #0x4000
        rsblt   r0, r0, #0xC000
4:      mov     r0, r0, lsl #16
        mov     r0, r0, lsr #16
5:      ldmfd   sp!, {r4-r6, lr}
        mov     r3, lr                  @ 170h
        bx      lr

@ 0Bh: R0 から R1 へ、16ビットか32ビットずつ写す。R2 のビット24が1なら、同じ値で埋める。
@ 16ビットずつ写すときの時間は、テストROMの答えに合わせてある。
cpu_set:
        stmfd   sp!, {r4-r7, lr}
        movs    r4, r2, lsl #11
        beq     5f
        tst     r2, #1 << 26
        moveq   r4, r4, lsr #10
        movne   r4, r4, lsr #9          @ バイト数
        reject_bios r4, 5f
        mov     r3, #4              @ ここの待ちと、使わないレジスタの保存で、時間を合わせる
1:      subs    r3, r3, #1
        bne     1b
        mov     r5, #0
        tst     r2, #1 << 26
        bne     3f

        tst     r2, #1 << 24
        bne     2f
1:      cmp     r5, r4
        bhs     5f
        ldrh    r3, [r0, r5]
        strh    r3, [r1, r5]
        add     r5, r5, #2
        b       1b
2:      ldrh    r3, [r0]
1:      cmp     r5, r4
        bhs     5f
        strh    r3, [r1, r5]
        add     r5, r5, #2
        b       1b

3:      add     r4, r1, r4
        tst     r2, #1 << 24
        bne     4f
1:      cmp     r1, r4
        bhs     5f
        ldmia   r0!, {r3}
        stmia   r1!, {r3}
        b       1b
4:      ldmia   r0!, {r3}
1:      cmp     r1, r4
        bhs     5f
        stmia   r1!, {r3}
        b       1b
5:      ldmfd   sp!, {r4-r7, lr}
        bx      lr

@ 0Ch: R0 から R1 へ、32バイトずつ写す。R2 のビット24が1なら、同じ値で埋める。
cpu_fast_set:
        stmfd   sp!, {r4-r10, lr}
        movs    r10, r2, lsl #11
        beq     3f
        mov     r10, r10, lsr #9
        reject_bios r10, 3f
        add     r10, r1, r10
        tst     r2, #1 << 24
        bne     2f
1:      ldmia   r0!, {r2-r9}
        stmia   r1!, {r2-r9}
        cmp     r1, r10
        blo     1b
        b       3f
2:      ldr     r2, [r0]
        mov     r3, r2
        mov     r4, r2
        mov     r5, r2
        mov     r6, r2
        mov     r7, r2
        mov     r8, r2
        mov     r9, r2
1:      stmia   r1!, {r2-r9}
        cmp     r1, r10
        blo     1b
3:      ldmfd   sp!, {r4-r10, lr}
        bx      lr

@ 0Dh: 実機の BIOS の合計。このファイルの合計ではない。
get_bios_checksum:
        ldr     r0, =0xBAAE187F
        bx      lr
        .ltorg

@ R\angle（1周が 10000h）の、R\sin と R\cos（小数14ビット）を求める。R12 を壊す。
        .macro  sine_cosine angle, sin, cos
        adr     r12, sine
        mov     \angle, \angle, lsr #8
        add     \cos, \angle, #64
        and     \cos, \cos, #0xFF
        mov     \cos, \cos, lsl #1
        ldrsh   \cos, [r12, \cos]
        mov     \angle, \angle, lsl #1
        ldrsh   \sin, [r12, \angle]
        .endm

@ 0Eh: 背景の拡大と回転の値を、R0 から読んで R1 へ書く。R2 は個数。
bg_affine_set:
        stmfd   sp!, {r4-r10, lr}
1:      subs    r2, r2, #1
        blt     2f
        ldrsh   r3, [r0, #12]           @ 横の倍率
        ldrsh   r4, [r0, #14]           @ 縦の倍率
        ldrh    r5, [r0, #16]
        sine_cosine r5, r6, r7
        mul14   r8, r3, r7              @ 横の倍率×cos
        mul14   r9, r3, r6              @ 横の倍率×sin
        mul14   r10, r4, r6             @ 縦の倍率×sin
        mul14   r5, r4, r7              @ 縦の倍率×cos
        ldrsh   r3, [r0, #8]            @ 画面の中心
        ldrsh   r4, [r0, #10]
        ldmia   r0, {r6, r7}            @ 絵の中心
        mul     r12, r8, r3
        sub     r6, r6, r12
        mla     r6, r9, r4, r6
        mul     r12, r10, r3
        sub     r7, r7, r12
        mul     r12, r5, r4
        sub     r7, r7, r12
        rsb     r9, r9, #0
        strh    r8, [r1]
        strh    r9, [r1, #2]
        strh    r10, [r1, #4]
        strh    r5, [r1, #6]
        str     r6, [r1, #8]
        str     r7, [r1, #12]
        add     r0, r0, #20
        add     r1, r1, #16
        b       1b
2:      ldmfd   sp!, {r4-r10, lr}
        bx      lr

@ 0Fh: 動く絵の拡大と回転の値を、R0 から読んで、R1 へ R3 バイトおきに書く。R2 は個数。
obj_affine_set:
        stmfd   sp!, {r4-r9, lr}
1:      subs    r2, r2, #1
        blt     2f
        ldrsh   r4, [r0], #2
        ldrsh   r5, [r0], #2
        ldrh    r6, [r0], #4
        sine_cosine r6, r7, r8
        mul14   r9, r4, r8
        strh    r9, [r1], r3
        mul14   r9, r4, r7
        rsb     r9, r9, #0
        strh    r9, [r1], r3
        mul14   r9, r5, r7
        strh    r9, [r1], r3
        mul14   r9, r5, r8
        strh    r9, [r1], r3
        b       1b
2:      ldmfd   sp!, {r4-r9, lr}
        bx      lr

@ sin(2π×番号÷256)×4000h。小数は切り捨てる。
sine:
        .hword  0, 402, 803, 1205, 1605, 2005, 2404, 2801
        .hword  3196, 3589, 3980, 4369, 4756, 5139, 5519, 5896
        .hword  6269, 6639, 7005, 7366, 7723, 8075, 8423, 8765
        .hword  9102, 9434, 9759, 10079, 10393, 10701, 11002, 11297
        .hword  11585, 11866, 12139, 12406, 12665, 12916, 13159, 13395
        .hword  13622, 13842, 14053, 14255, 14449, 14634, 14810, 14978
        .hword  15136, 15286, 15426, 15557, 15678, 15790, 15892, 15985
        .hword  16069, 16142, 16206, 16260, 16305, 16339, 16364, 16379
        .hword  16384, 16379, 16364, 16339, 16305, 16260, 16206, 16142
        .hword  16069, 15985, 15892, 15790, 15678, 15557, 15426, 15286
        .hword  15136, 14978, 14810, 14634, 14449, 14255, 14053, 13842
        .hword  13622, 13395, 13159, 12916, 12665, 12406, 12139, 11866
        .hword  11585, 11297, 11002, 10701, 10393, 10079, 9759, 9434
        .hword  9102, 8765, 8423, 8075, 7723, 7366, 7005, 6639
        .hword  6269, 5896, 5519, 5139, 4756, 4369, 3980, 3589
        .hword  3196, 2801, 2404, 2005, 1605, 1205, 803, 402
        .hword  0, -402, -803, -1205, -1605, -2005, -2404, -2801
        .hword  -3196, -3589, -3980, -4369, -4756, -5139, -5519, -5896
        .hword  -6269, -6639, -7005, -7366, -7723, -8075, -8423, -8765
        .hword  -9102, -9434, -9759, -10079, -10393, -10701, -11002, -11297
        .hword  -11585, -11866, -12139, -12406, -12665, -12916, -13159, -13395
        .hword  -13622, -13842, -14053, -14255, -14449, -14634, -14810, -14978
        .hword  -15136, -15286, -15426, -15557, -15678, -15790, -15892, -15985
        .hword  -16069, -16142, -16206, -16260, -16305, -16339, -16364, -16379
        .hword  -16384, -16379, -16364, -16339, -16305, -16260, -16206, -16142
        .hword  -16069, -15985, -15892, -15790, -15678, -15557, -15426, -15286
        .hword  -15136, -14978, -14810, -14634, -14449, -14255, -14053, -13842
        .hword  -13622, -13395, -13159, -12916, -12665, -12406, -12139, -11866
        .hword  -11585, -11297, -11002, -10701, -10393, -10079, -9759, -9434
        .hword  -9102, -8765, -8423, -8075, -7723, -7366, -7005, -6639
        .hword  -6269, -5896, -5519, -5139, -4756, -4369, -3980, -3589
        .hword  -3196, -2801, -2404, -2005, -1605, -1205, -803, -402

@ 10h: R0 のデータの1つずつのビット幅を広げて、R1 へ書く。R2 は、幅などの指定。
bit_unpack:
        stmfd   sp!, {r4-r10, lr}
        ldrh    r4, [r2]                @ 元のバイト数
        ldrb    r5, [r2, #2]            @ 元の幅
        ldrb    r6, [r2, #3]            @ 先の幅
        ldr     r7, [r2, #4]            @ 足す値。ビット31は、0にも足すか
        reject_bios r4, 3f
        cmp     r5, #0
        beq     3f
        bic     r8, r7, #0x80000000
        rsb     r12, r5, #8
        mov     r3, #0xFF
        mov     r12, r3, lsr r12        @ 元の1つ分のマスク
        mov     r9, #0                  @ 書く途中の32ビット
        mov     r10, #0                 @ たまったビット数
1:      subs    r4, r4, #1
        blt     3f
        ldrb    r3, [r0], #1
        mov     lr, #8
2:      ands    r2, r3, r12
        tsteq   r7, #0x80000000
        addne   r2, r2, r8
        orr     r9, r9, r2, lsl r10
        add     r10, r10, r6
        cmp     r10, #32
        strhs   r9, [r1], #4
        movhs   r9, #0
        movhs   r10, #0
        mov     r3, r3, lsr r5
        subs    lr, lr, r5
        bgt     2b
        b       1b
3:      ldmfd   sp!, {r4-r10, lr}
        bx      lr

@ 展開したデータの1バイト \value を、R1 へ書いて進める。
@ \width が16なら、2バイトそろってから書く。そのとき R8 に1つ目を取っておき、R12 を壊す。
        .macro  put value, width
        .if     \width == 16
        tst     r1, #1
        moveq   r8, \value
        orrne   r12, r8, \value, lsl #8
        strhne  r12, [r1, #-1]
        add     r1, r1, #1
        .else
        strb    \value, [r1], #1
        .endif
        .endm

@ R0 の先頭から、展開後の大きさを R4 に読んで進める。無ければ \target へ移る。
        .macro  read_size target
        ldr     r4, [r0], #4
        movs    r4, r4, lsr #8
        beq     \target
        reject_bios r4, \target
        .endm

@ 11h・12h: 前に出たデータの繰り返しを使う圧縮（LZ77）を展開する。
        .macro  lz77 width
        stmfd   sp!, {r4-r8, lr}
        read_size 5f
1:      ldrb    r5, [r0], #1            @ 8つ分の種類。上のビットから使う
        mov     r6, #8
2:      ldrb    r3, [r0], #1
        tst     r5, #0x80
        bne     3f
        put     r3, \width
        subs    r4, r4, #1
        beq     5f
        b       4f
3:      ldrb    r7, [r0], #1
        orr     r7, r7, r3, lsl #8
        bic     r7, r7, #0xF000
        sub     r7, r1, r7
        sub     r7, r7, #1              @ 写す元
        mov     lr, r3, lsr #4
        add     lr, lr, #3              @ 長さ
6:      ldrb    r3, [r7], #1
        put     r3, \width
        subs    r4, r4, #1
        beq     5f
        subs    lr, lr, #1
        bne     6b
4:      mov     r5, r5, lsl #1
        subs    r6, r6, #1
        bne     2b
        b       1b
5:      ldmfd   sp!, {r4-r8, lr}
        bx      lr
        .endm

lz77_8bit:
        lz77    8
lz77_16bit:
        lz77    16

@ 13h: よく出る値ほど短く表す圧縮（ハフマン）を展開する。32ビットずつ書く。
huffman:
        stmfd   sp!, {r4-r10, lr}
        ldr     r4, [r0]
        ands    r5, r4, #0x0F           @ 1つのビット数
        beq     4f
        movs    r4, r4, lsr #8
        beq     4f
        reject_bios r4, 4f
        ldrb    r7, [r0, #4]!           @ 木の大きさ
        add     r6, r0, #1              @ 木の根
        add     r0, r0, r7, lsl #1
        add     r0, r0, #2              @ 圧縮されたデータ
        mov     r8, #0                  @ 書く途中の32ビット
        mov     r9, #0                  @ たまったビット数
        mov     r10, r6                 @ いまの節
1:      ldr     r3, [r0], #4
        mov     r2, #32
2:      ldrb    r12, [r10]
        and     lr, r12, #0x3F
        bic     r10, r10, #1
        add     r10, r10, lr, lsl #1
        add     r10, r10, #2
        movs    r3, r3, lsl #1
        addcs   r10, r10, #1
        movcs   r12, r12, lsl #1
        tst     r12, #0x80              @ 次が値か
        beq     3f
        ldrb    r12, [r10]
        mov     r10, r6
        orr     r8, r8, r12, lsl r9
        add     r9, r9, r5
        cmp     r9, #32
        blo     3f
        str     r8, [r1], #4
        mov     r8, #0
        mov     r9, #0
        subs    r4, r4, #4
        ble     4f
3:      subs    r2, r2, #1
        bne     2b
        b       1b
4:      ldmfd   sp!, {r4-r10, lr}
        bx      lr

@ 14h・15h: 同じ値の続きをまとめる圧縮（ランレングス）を展開する。
        .macro  run_length width
        stmfd   sp!, {r4-r8, lr}
        read_size 4f
1:      ldrb    r5, [r0], #1
        and     r6, r5, #0x7F
        tst     r5, #0x80
        bne     3f
        add     r6, r6, #1
2:      ldrb    r3, [r0], #1
        put     r3, \width
        subs    r4, r4, #1
        beq     4f
        subs    r6, r6, #1
        bne     2b
        b       1b
3:      add     r6, r6, #3
        ldrb    r3, [r0], #1
5:      put     r3, \width
        subs    r4, r4, #1
        beq     4f
        subs    r6, r6, #1
        bne     5b
        b       1b
4:      ldmfd   sp!, {r4-r8, lr}
        bx      lr
        .endm

run_length_8bit:
        run_length 8
run_length_16bit:
        run_length 16

@ 16h・17h: 前の値との差から、元の値に戻す。
        .macro  diff8 width
        stmfd   sp!, {r4, r8, lr}
        read_size 2f
        mov     r3, #0
1:      ldrb    lr, [r0], #1
        add     r3, r3, lr
        and     r3, r3, #0xFF
        put     r3, \width
        subs    r4, r4, #1
        bne     1b
2:      ldmfd   sp!, {r4, r8, lr}
        bx      lr
        .endm

diff8_8bit:
        diff8   8
diff8_16bit:
        diff8   16

@ 18h: 16ビットの値どうしの差から、元の値に戻す。
diff16:
        stmfd   sp!, {r4, lr}
        read_size 2f
        mov     r3, #0
1:      ldrh    lr, [r0], #2
        add     r3, r3, lr
        strh    r3, [r1], #2
        subs    r4, r4, #2
        bgt     1b
2:      ldmfd   sp!, {r4, lr}
        bx      lr

@ 19h: 音の基準の値を、雑音が出ないよう少しずつ、0（R0 が0）か 200h に近づける。
sound_bias:
        mov     r12, #IO
        cmp     r0, #0
        movne   r0, #0x200
        ldrh    r1, [r12, #0x88]
        mov     r3, r1, lsr #10
        mov     r3, r3, lsl #10         @ 上のビットは変えない
        bic     r1, r1, r3
        bic     r1, r1, #1
1:      cmp     r1, r0
        bxeq    lr
        addlo   r1, r1, #2
        subhi   r1, r1, #2
        orr     r2, r3, r1
        strh    r2, [r12, #0x88]
        mov     r2, #8
2:      subs    r2, r2, #1
        bne     2b
        b       1b

@ 1Fh: 波形 R0 を、音の高さ R1（半音ごと）と R2（半音の1/256ごと）で鳴らす周波数。
@ 高さ180で、波形に書かれた周波数になる。
midi_key_to_freq:
        ldr     r0, [r0, #4]
        and     r1, r1, #0xFF
        and     r2, r2, #0xFF
        cmp     r1, #179
        movhs   r1, #179
        movhi   r2, #0xFF
        mov     r3, #14                 @ 1オクターブ下がるごとに、半分にする
1:      cmp     r1, #12
        subhs   r1, r1, #12
        subhs   r3, r3, #1
        bhs     1b
        stmfd   sp!, {r4, lr}
        adr     r12, semitones
        add     r12, r12, r1, lsl #2
        ldmia   r12, {r4, r12}
        sub     r12, r12, r4            @ 半音の間は、まっすぐにつなぐ
        umull   r1, lr, r12, r2
        mov     r1, r1, lsr #8
        orr     r1, r1, lr, lsl #24
        add     r4, r4, r1
        umull   r1, r2, r4, r0
        mov     r0, r2, lsr r3
        ldmfd   sp!, {r4, lr}
        bx      lr

@ 2 の（番号÷12）乗×8000_0000h。最後だけ、32ビットに収まる一番大きい値。
semitones:
        .word   0x80000000, 0x879C7C96, 0x8FACD61E, 0x9837F051
        .word   0xA14517CC, 0xAADC0847, 0xB504F333, 0xBFC886BB
        .word   0xCB2FF529, 0xD744FCCA, 0xE411F03A, 0xF1A1BF38
        .word   0xFFFFFFFF

@ 25h: 通信ケーブルの先の本体を動かす。通信はまだ無いので、いつも失敗（1）。
multi_boot:
        mov     r0, #1
        bx      lr

        .include "music.s"

        .org    0x4000
