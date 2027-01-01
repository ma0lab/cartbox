@ 音楽の再生（1Ah〜1Eh・28h・29h）。bios.s から読み込む。
@
@ 呼び出し方・作業領域の並び・音量の変わり方は、GBATEK のとおり。
@ 資料に無い、混ぜる精度・残響・音の入れ物の大きさ・「さわってはいけない」ところの使い方は、
@ ここで決めた。本物と同じ音にはならない。
@
@ 再生の周波数は、どれも1画面でちょうど割り切れる。そこで、音の入れ物を1画面分ずつに区切り、
@ 鳴らしている区切りの次に、新しい音を作る。タイマー0の速さで、DMA1 が右、DMA2 が左を送る。

        @ 作業領域
        .equ    MUSIC_AREA, -0x10       @ 作業領域の番地を置くところ。0300_7FF0 が、IO の少し手前にも見える
        .equ    AREA_IDENT, 0x00
        .equ    AREA_SLICE, 0x04        @ 鳴らしている区切り
        .equ    AREA_REVERB, 0x05
        .equ    AREA_COUNT, 0x06        @ 同時に鳴らす数
        .equ    AREA_VOLUME, 0x07
        .equ    AREA_LENGTH, 0x08       @ 1つの区切りの音の数（2バイト）
        .equ    AREA_SLICES, 0x0A       @ 区切りの数
        .equ    AREA_STATE, 0x0B
        .equ    AREA_PERIOD, 0x0C       @ 1音のクロック数
        .equ    AREA_CHANNELS, 0x14
        .equ    MAX_CHANNELS, 12
        .equ    CHANNEL_SIZE, 0x30
        .equ    AREA_BUFFER, AREA_CHANNELS + MAX_CHANNELS * CHANNEL_SIZE
        .equ    BUFFER_SIZE, 1408       @ 片側。一番速い周波数の、1画面分の2倍
        .equ    AREA_SIZE, AREA_BUFFER + BUFFER_SIZE * 2

        .equ    IDENT_READY, 0x58424D43
        .equ    IDENT_BUSY, IDENT_READY + 1

        @ AREA_STATE の値
        .equ    STOPPED, 0
        .equ    WAITING, 1              @ 次の 1Dh で始める
        .equ    PLAYING, 2

        @ 1つの音。00h・02h〜07h・0Ch・10h は、ソフトが書く。
        .equ    CHANNEL_FLAGS, 0x00
        .equ    CHANNEL_RIGHT, 0x02
        .equ    CHANNEL_LEFT, 0x03
        .equ    CHANNEL_ATTACK, 0x04
        .equ    CHANNEL_DECAY, 0x05
        .equ    CHANNEL_SUSTAIN, 0x06
        .equ    CHANNEL_RELEASE, 0x07
        .equ    CHANNEL_LEVEL, 0x08     @ 今の音量
        .equ    CHANNEL_FREQUENCY, 0x0C
        .equ    CHANNEL_WAVE, 0x10
        .equ    CHANNEL_PLACE, 0x14     @ 次に読む番地と、その小数
        .equ    CHANNEL_FRACTION, 0x18
        .equ    CHANNEL_STEP_FRACTION, 0x1C     @ 1音ごとに進む量
        .equ    CHANNEL_STEP, 0x20
        .equ    CHANNEL_END, 0x24
        .equ    CHANNEL_LOOP, 0x28      @ くり返す長さ。0なら、くり返さない
        .equ    CHANNEL_MIX_RIGHT, 0x2C @ 音量をすべて掛けたもの
        .equ    CHANNEL_MIX_LEFT, 0x2D

        @ CHANNEL_FLAGS の値
        .equ    START, 0x80
        .equ    KEY_OFF, 0x40
        .equ    ATTACKING, 1
        .equ    DECAYING, 2
        .equ    SUSTAINING, 3

        @ 波形
        .equ    WAVE_FLAGS, 0x03        @ 先頭から4バイト目
        .equ    WAVE_LOOP_FLAG, 0x40    @ WAVE_FLAGS の値
        .equ    WAVE_LOOP, 0x08
        .equ    WAVE_SIZE, 0x0C
        .equ    WAVE_DATA, 0x10

        .equ    MAX_STEP, 255

        @ 混ぜている間に、スタックに置くもの。先頭は、左右の途中の合計
        .equ    MIX_BLOCK, 16           @ 一度に混ぜる数（偶数）
        .equ    MIX_AREA, MIX_BLOCK * 8
        .equ    MIX_OUTPUT, MIX_AREA + 4
        .equ    MIX_LEFT, MIX_AREA + 8
        .equ    MIX_COUNT, MIX_AREA + 12
        .equ    MIX_CHANNELS, MIX_AREA + 16
        .equ    MIX_LINK, MIX_AREA + 20
        .equ    MIX_FRAME, MIX_AREA + 24

        .equ    DMA1, 0xBC
        .equ    DMA2, 0xC8
        .equ    TIMER0, 0x100
        .equ    SOUND_CONTROL, 0x82
        .equ    SOUND_SWITCH, 0x84
        .equ    SOUND_BIAS, 0x88
        .equ    FIFO_A, 0xA0
        .equ    FIFO_LEAD, 5            @ 始めに入れておく無音（4音ずつ）。DMA が、画面の変わり目に重ならなくなる

@ R0 が、本体のメモリの、4の倍数の番地なら、Z が立つ。R1 を壊す。
        .macro  check_area
        and     r1, r0, #0xFE000000
        teq     r1, #0x02000000
        tsteq   r0, #3
        .endm

@ R0 に作業領域、R1 にその目印、R3 に IDENT_READY、R12 に IO を入れる。
@ 用意ができていて、混ぜている途中でもなければ、Z が立つ。
find_area:
        mov     r12, #IO
        ldr     r0, [r12, #MUSIC_AREA]
        check_area
        ldreq   r1, [r0, #AREA_IDENT]
        movne   r1, #0
        ldr     r3, =IDENT_READY
        cmp     r1, r3
        bx      lr

@ find_area と同じ。ただし、混ぜている途中でもよい。用意ができていなければ、\target へ移る。
        .macro  find_started_area target
        bl      find_area
        sub     r1, r1, r3
        cmp     r1, #IDENT_BUSY - IDENT_READY
        bhi     \target
        .endm

@ 割り込みを止める。R9 に元の CPSR を入れておき、msr cpsr_c, r9 で戻す。\temp を壊す。
        .macro  block_interrupts temp
        orr     \temp, r9, #0x80
        msr     cpsr_c, \temp
        .endm

@ 1Ah: 作業領域 R0 を用意する。
music_init:
        check_area
        bxne    lr
        stmfd   sp!, {r4, lr}
        mov     r4, r0
        mov     r12, #IO
        bl      stop_music_dma
        str     r4, [r12, #MUSIC_AREA]
        ldr     r1, =AREA_SIZE
        bl      fill_zero
        mov     r0, #0x80
        strb    r0, [r12, #SOUND_SWITCH]
        ldrh    r0, [r12, #SOUND_CONTROL]
        and     r0, r0, #3              @ ほかの音の大きさは、変えない
        orr     r0, r0, #0xA900         @ 右に A、左に B。たまっている音は捨てる
        orr     r0, r0, #0x000C
        strh    r0, [r12, #SOUND_CONTROL]
        mov     r0, #WAITING
        strb    r0, [r4, #AREA_STATE]
        ldr     r0, =IDENT_READY
        str     r0, [r4, #AREA_IDENT]
        ldr     r0, =0x0094F800         @ 13379Hz・8ビット・音量15・8音
        bl      music_mode
        ldmfd   sp!, {r4, lr}
        bx      lr

@ 1Bh: 再生のしかたを R0 に変える。0のところと、決まりに無い値のところは、変えない。
music_mode:
        stmfd   sp!, {r4, r5, lr}
        mov     r5, r0
        bl      find_area
        bne     9f
        mov     r4, r0

        tst     r5, #0x80
        andne   r0, r5, #0x7F
        strbne  r0, [r4, #AREA_REVERB]

        mov     r0, r5, lsr #12
        ands    r0, r0, #0xF
        strbne  r0, [r4, #AREA_VOLUME]

        mov     r0, r5, lsr #20
        and     r0, r0, #0xF
        sub     r0, r0, #8
        cmp     r0, #3
        ldrbls  r1, [r12, #SOUND_BIAS + 1]
        bicls   r1, r1, #0xC0
        orrls   r1, r1, r0, lsl #6
        strbls  r1, [r12, #SOUND_BIAS + 1]

        mov     r0, r5, lsr #8
        and     r0, r0, #0xF
        sub     r1, r0, #1
        cmp     r1, #MAX_CHANNELS
        bhs     2f
        strb    r0, [r4, #AREA_COUNT]
        mov     r1, #CHANNEL_SIZE       @ 使わなくなった音は止める
        mla     r2, r0, r1, r4
        mov     r1, #0
1:      cmp     r0, #MAX_CHANNELS
        strblo  r1, [r2, #AREA_CHANNELS + CHANNEL_FLAGS]
        addlo   r2, r2, #CHANNEL_SIZE
        addlo   r0, r0, #1
        blo     1b
2:
        mov     r0, r5, lsr #16
        and     r0, r0, #0xF
        sub     r0, r0, #1
        cmp     r0, #12
        bhs     9f
        adr     r1, music_rates
        ldr     r5, [r1, r0, lsl #2]
        bl      stop_music_dma
        mov     r0, r5, lsr #22
        strb    r0, [r4, #AREA_SLICES]
        mov     r0, r5, lsl #10
        mov     r0, r0, lsr #22
        strh    r0, [r4, #AREA_LENGTH]
        mov     r0, r5, lsl #20
        mov     r0, r0, lsr #20
        str     r0, [r4, #AREA_PERIOD]
        ldrb    r0, [r4, #AREA_STATE]
        cmp     r0, #PLAYING
        moveq   r0, #WAITING
        strbeq  r0, [r4, #AREA_STATE]
        mov     r0, r4
        bl      clear_buffer
9:      ldmfd   sp!, {r4, r5, lr}
        bx      lr

@ 周波数ごとの、区切りの数（上の10ビット）・1区切りの音の数（10ビット）・1音のクロック数（12ビット）。
@ 音の数×クロック数は、どれも1画面の 280896。区切りを全部合わせた音の数は、DMA が一度に送る16の倍数。
@ 1区切りの音の数は、2つずつ混ぜるところがあるので、偶数にする。
        .macro  rate slices, length, period
        .word   \slices << 22 | \length << 12 | \period
        .endm
music_rates:
        rate    6, 96, 2926             @ 5734Hz
        rate    4, 132, 2128            @ 7884Hz
        rate    6, 176, 1596            @ 10512Hz
        rate    6, 224, 1254            @ 13379Hz
        rate    4, 264, 1064            @ 15768Hz
        rate    4, 304, 924             @ 18157Hz
        rate    4, 352, 798             @ 21024Hz
        rate    3, 448, 627             @ 26758Hz
        rate    2, 528, 532             @ 31536Hz
        rate    2, 608, 462             @ 36314Hz
        rate    2, 672, 418             @ 40137Hz
        rate    2, 704, 399             @ 42048Hz
        .ltorg

@ 1Dh: V-Blank のたびに呼ばれ、次の区切りへ進む。最後まで来たら、DMA を先頭に戻す。
music_vsync:
        stmfd   sp!, {lr}
        find_started_area 9f
        ldrb    r1, [r0, #AREA_STATE]
        cmp     r1, #PLAYING
        beq     2f
        cmp     r1, #WAITING
        bne     9f
        bl      stop_music_dma
        bl      reset_fifos
        mov     r1, #0
        str     r1, [r12, #TIMER0]      @ 一度止めないと、新しい速さで始まらない
        strb    r1, [r0, #AREA_SLICE]
        mov     r3, #FIFO_LEAD
1:      str     r1, [r12, #FIFO_A]
        str     r1, [r12, #FIFO_A + 4]
        subs    r3, r3, #1
        bne     1b
        mov     r1, #PLAYING
        strb    r1, [r0, #AREA_STATE]
        bl      start_music_dma
        ldr     r1, [r0, #AREA_PERIOD]
        rsb     r1, r1, #0x810000       @ 上の 80h で、動かす
        str     r1, [r12, #TIMER0]
        b       9f
2:      ldrb    r1, [r0, #AREA_SLICE]
        ldrb    r3, [r0, #AREA_SLICES]
        add     r1, r1, #1
        cmp     r1, r3
        movhs   r1, #0
        strb    r1, [r0, #AREA_SLICE]
        blhs    start_music_dma
9:      ldmfd   sp!, {lr}
        bx      lr

@ 28h: V-Blank が来なくなる前に、音を止める。
music_vsync_off:
        stmfd   sp!, {lr}
        find_started_area 9f
        mov     r1, #STOPPED
        strb    r1, [r0, #AREA_STATE]
        bl      stop_music_dma
        bl      reset_fifos
9:      ldmfd   sp!, {lr}
        bx      lr

@ 29h: 28h で止めた音を、次の 1Dh から、また鳴らす。
@ 28h は 1Ch の途中にも呼ばれ、そのあとにも音が書かれるので、音の入れ物は、ここで0にする。
music_vsync_on:
        stmfd   sp!, {r4, lr}
        find_started_area 9f
        ldrb    r1, [r0, #AREA_STATE]
        cmp     r1, #STOPPED
        bne     9f
        mov     r4, r0
        bl      clear_buffer
        mov     r1, #WAITING
        strb    r1, [r4, #AREA_STATE]
9:      ldmfd   sp!, {r4, lr}
        bx      lr

@ 1Eh: 全部の音を止める。
music_clear:
        stmfd   sp!, {lr}
        find_started_area 9f
        add     r1, r0, #AREA_CHANNELS
        mov     r2, #MAX_CHANNELS
        mov     r3, #0
1:      strb    r3, [r1, #CHANNEL_FLAGS]
        add     r1, r1, #CHANNEL_SIZE
        subs    r2, r2, #1
        bne     1b
        bl      clear_buffer
9:      ldmfd   sp!, {lr}
        bx      lr

@ R0 の作業領域の、音の入れ物の先頭から送り始める。R1・R3 を壊す。
start_music_dma:
        mov     r1, #0
        str     r1, [r12, #DMA1 + 8]
        str     r1, [r12, #DMA2 + 8]
        add     r1, r0, #AREA_BUFFER
        str     r1, [r12, #DMA1]
        add     r1, r1, #BUFFER_SIZE
        str     r1, [r12, #DMA2]
        add     r3, r12, #FIFO_A
        str     r3, [r12, #DMA1 + 4]
        add     r3, r3, #4
        str     r3, [r12, #DMA2 + 4]
        mov     r1, #0xB6000000         @ 音が頼むたびに、4音×4を、同じ宛先へ送る
        orr     r1, r1, #0x00400000
        str     r1, [r12, #DMA1 + 8]
        str     r1, [r12, #DMA2 + 8]
        bx      lr

@ 送るのを止める。R1 を壊す。
@ タイマー0は動かしておく。止めると、最後の音の高さが出たままになり、ほかの音が割れる。
stop_music_dma:
        mov     r1, #0
        str     r1, [r12, #DMA1 + 8]
        str     r1, [r12, #DMA2 + 8]
        bx      lr

@ 送り終えて、まだ鳴っていない音を捨てる。R1 を壊す。
reset_fifos:
        ldrh    r1, [r12, #SOUND_CONTROL]
        orr     r1, r1, #0x8800
        strh    r1, [r12, #SOUND_CONTROL]
        bx      lr

@ 作業領域 R0 の、音の入れ物を0にする。R0・R1・R3 を壊す。
clear_buffer:
        add     r0, r0, #AREA_BUFFER
        mov     r1, #BUFFER_SIZE * 2

@ R0 から R1 バイト（4の倍数）を0にする。R3 を壊す。
@ bios.s の clear_words を変えて使うと、01h の時間が延びて、今動いているソフトの動きが変わる。
fill_zero:
        mov     r3, #0
1:      str     r3, [r0], #4
        subs    r1, r1, #4
        bne     1b
        bx      lr

@ 1Ch: 次の区切りの音を作る。
music_main:
        stmfd   sp!, {r4-r10, lr}
        bl      find_area
        bne     9f
        ldrb    r1, [r0, #AREA_STATE]
        cmp     r1, #PLAYING
        bne     9f
        add     r1, r3, #IDENT_BUSY - IDENT_READY
        str     r1, [r0, #AREA_IDENT]
        mov     r4, r0

        ldr     r7, [r4, #AREA_PERIOD]
        ldrb    r8, [r4, #AREA_VOLUME]
        add     r8, r8, #1
        ldrb    r6, [r4, #AREA_COUNT]
        add     r5, r4, #AREA_CHANNELS
        mrs     r9, cpsr
1:      block_interrupts r0             @ 割り込みの中で CHANNEL_FLAGS を変えるソフトがある
        ldrb    r0, [r5, #CHANNEL_FLAGS]
        cmp     r0, #0
        blne    update_channel
        msr     cpsr_c, r9
        add     r5, r5, #CHANNEL_SIZE
        subs    r6, r6, #1
        bne     1b

        ldrb    r0, [r4, #AREA_SLICE]   @ 鳴らしている区切りの次
        ldrb    r1, [r4, #AREA_SLICES]
        add     r0, r0, #1
        cmp     r0, r1
        movhs   r0, #0
        ldrh    r9, [r4, #AREA_LENGTH]
        add     r10, r4, #AREA_BUFFER
        mla     r10, r0, r9, r10
        sub     sp, sp, #MIX_FRAME
        str     r4, [sp, #MIX_AREA]
        bl      mix
        add     sp, sp, #MIX_FRAME

        ldr     r1, =IDENT_READY
        str     r1, [r4, #AREA_IDENT]
9:      ldmfd   sp!, {r4-r10, lr}
        bx      lr

@ 音 R5 の音量を1画面分だけ進め、混ぜるときの値を決める。
@ R0 は CHANNEL_FLAGS、R7 は1音のクロック数、R8 は全体の音量（16 がそのまま）。
update_channel:
        tst     r0, #START
        beq     1f
        tst     r0, #KEY_OFF
        bne     stop_channel
        ldr     r1, [r5, #CHANNEL_WAVE]
        cmp     r1, #0
        ldrne   r2, [r1, #WAVE_SIZE]
        cmpne   r2, #0
        beq     stop_channel
        add     r3, r1, #WAVE_DATA
        str     r3, [r5, #CHANNEL_PLACE]
        add     r3, r3, r2
        str     r3, [r5, #CHANNEL_END]
        ldr     r3, [r1, #WAVE_LOOP]
        ldrb    r1, [r1, #WAVE_FLAGS]
        subs    r2, r2, r3
        movls   r2, #0
        tst     r1, #WAVE_LOOP_FLAG
        moveq   r2, #0
        str     r2, [r5, #CHANNEL_LOOP]
        mov     r1, #0
        str     r1, [r5, #CHANNEL_FRACTION]
        strb    r1, [r5, #CHANNEL_LEVEL]
        mov     r0, #ATTACKING
        strb    r0, [r5, #CHANNEL_FLAGS]

1:      tst     r0, #3                  @ 止まった音には、前の音量と場所が残っている
        beq     stop_channel
        ldrb    r1, [r5, #CHANNEL_LEVEL]
        tst     r0, #KEY_OFF
        beq     2f
        ldrb    r2, [r5, #CHANNEL_RELEASE]
        mul     r3, r1, r2
        movs    r1, r3, lsr #8
        beq     stop_channel
        b       4f
2:      cmp     r0, #DECAYING
        bhi     4f
        beq     3f
        ldrb    r2, [r5, #CHANNEL_ATTACK]
        add     r1, r1, r2
        cmp     r1, #255
        movhs   r1, #255
        movhs   r0, #DECAYING
        strbhs  r0, [r5, #CHANNEL_FLAGS]
        b       4f
3:      ldrb    r2, [r5, #CHANNEL_DECAY]
        mul     r3, r1, r2
        mov     r1, r3, lsr #8
        ldrb    r2, [r5, #CHANNEL_SUSTAIN]
        cmp     r1, r2
        bhi     4f
        movs    r1, r2
        beq     stop_channel
        mov     r0, #SUSTAINING
        strb    r0, [r5, #CHANNEL_FLAGS]

4:      strb    r1, [r5, #CHANNEL_LEVEL]
        mul     r2, r1, r8
        ldrb    r1, [r5, #CHANNEL_RIGHT]
        mul     r0, r2, r1
        mov     r0, r0, lsr #12
        strb    r0, [r5, #CHANNEL_MIX_RIGHT]
        ldrb    r1, [r5, #CHANNEL_LEFT]
        mul     r0, r2, r1
        mov     r0, r0, lsr #12
        strb    r0, [r5, #CHANNEL_MIX_LEFT]

        ldr     r0, [r5, #CHANNEL_FREQUENCY]
        mov     r1, r7, lsl #8          @ 再生の周波数の逆数（2の32乗倍）
        umull   r2, r3, r0, r1
        cmp     r3, #MAX_STEP
        movhi   r3, #MAX_STEP
        str     r2, [r5, #CHANNEL_STEP_FRACTION]
        str     r3, [r5, #CHANNEL_STEP]
        bx      lr

stop_channel:
        mov     r0, #0
        strb    r0, [r5, #CHANNEL_FLAGS]
        bx      lr

@ 24ビットの \reg を、8ビットに丸める。
        .macro  to_sample reg
        add     \reg, \reg, #0x8000
        mov     \reg, \reg, asr #16
        cmp     \reg, #127
        movgt   \reg, #127
        cmn     \reg, #128
        mvnlt   \reg, #127
        .endm

@ 作業領域 R4 の音を全部混ぜて、R10 から R9 個書く。スタックに、MIX_FRAME の場所を取っておく。
@ R4 のほかは、すべて壊す。
mix:
        str     lr, [sp, #MIX_LINK]
mix_block:
        str     r10, [sp, #MIX_OUTPUT]
        str     r9, [sp, #MIX_LEFT]
        cmp     r9, #MIX_BLOCK
        movhi   r9, #MIX_BLOCK
        str     r9, [sp, #MIX_COUNT]
        mov     r0, #0
        mov     r1, #0
        mov     r2, #0
        mov     r3, #0
        mov     r5, sp
        .rept   MIX_BLOCK / 2
        stmia   r5!, {r0-r3}
        .endr
        add     r12, r4, #AREA_CHANNELS
        ldrb    r0, [r4, #AREA_COUNT]

mix_channel:
        str     r0, [sp, #MIX_CHANNELS]
        ldrb    r0, [r12, #CHANNEL_FLAGS]
        cmp     r0, #0
        beq     4f
        tst     r0, #START              @ 混ぜている途中で始まった音は、次の画面から
        bne     4f
        add     r0, r12, #CHANNEL_PLACE
        ldmia   r0, {r3-r6, r9, lr}
        ldrb    r7, [r12, #CHANNEL_MIX_RIGHT]
        ldrb    r8, [r12, #CHANNEL_MIX_LEFT]
        ldr     r11, [sp, #MIX_COUNT]
        mov     r10, sp
        cmp     r6, #0
        addeq   r0, r3, r11             @ 進むのは、1音に多くて1つ
        cmpeq   r0, r9
        bhs     1f
        @ 進む量が1より小さく、終わりにも届かない。波形の読み込みは遅いので、進んだときだけ読む。
        @ R0 は前の音の256倍、R1 は次の音との差。R6・R9 は、もう要らない。
        ldrsb   r0, [r3]
        ldrsb   r1, [r3, #1]!
        sub     r1, r1, r0
        mov     r0, r0, lsl #8
7:      .rept   2
        mov     r2, r4, lsr #24
        mla     r6, r1, r2, r0
        ldmia   r10, {r2, r9}
        mla     r2, r6, r7, r2
        mla     r9, r6, r8, r9
        stmia   r10!, {r2, r9}
        adds    r4, r4, r5
        addcs   r0, r0, r1, lsl #8
        ldrsbcs r1, [r3, #1]!
        subcs   r1, r1, r0, asr #8
        .endr
        subs    r11, r11, #2
        bne     7b
        sub     r3, r3, #1
        add     r0, r12, #CHANNEL_PLACE
        stmia   r0, {r3, r4}
        b       4f
1:      ldrsb   r0, [r3]                @ 前後の音の間を、まっすぐにつなぐ
        ldrsb   r1, [r3, #1]
        mov     r2, r4, lsr #24
        sub     r1, r1, r0
        mul     r1, r2, r1
        add     r0, r1, r0, lsl #8
        ldmia   r10, {r1, r2}
        mla     r1, r0, r7, r1
        mla     r2, r0, r8, r2
        stmia   r10!, {r1, r2}
        adds    r4, r4, r5
        adc     r3, r3, r6
        cmp     r3, r9
        bhs     3f
2:      subs    r11, r11, #1
        bne     1b
        add     r0, r12, #CHANNEL_PLACE
        stmia   r0, {r3, r4}
        b       4f
3:      cmp     lr, #0                  @ 終わりまで来た
        beq     8f
        sub     r3, r3, lr
        cmp     r3, r9
        bhs     3b
        b       2b
8:      mrs     r9, cpsr
        block_interrupts r0
        ldrb    r0, [r12, #CHANNEL_FLAGS]
        tst     r0, #START              @ 割り込みの中で、また始められた音は、止めない
        strbeq  lr, [r12, #CHANNEL_FLAGS]
        msr     cpsr_c, r9
4:      add     r12, r12, #CHANNEL_SIZE
        ldr     r0, [sp, #MIX_CHANNELS]
        subs    r0, r0, #1
        bne     mix_channel

        ldr     r4, [sp, #MIX_AREA]
        ldr     r10, [sp, #MIX_OUTPUT]
        ldr     r9, [sp, #MIX_COUNT]
        ldrb    r8, [r4, #AREA_REVERB]
        and     r8, r8, #0x7F
        mov     r5, #BUFFER_SIZE
        mov     r3, sp
5:      ldmia   r3!, {r0, r1}
        cmp     r8, #0
        beq     6f
        ldrsb   r2, [r10]               @ 残響。ここに残っている、1周前の音を足す
        mul     r6, r2, r8
        add     r0, r0, r6, lsl #8
        ldrsb   r2, [r10, r5]
        mul     r6, r2, r8
        add     r1, r1, r6, lsl #8
6:      to_sample r0
        to_sample r1
        strb    r1, [r10, r5]
        strb    r0, [r10], #1
        subs    r9, r9, #1
        bne     5b

        ldr     r9, [sp, #MIX_LEFT]
        ldr     r0, [sp, #MIX_COUNT]
        subs    r9, r9, r0
        bne     mix_block
        ldr     lr, [sp, #MIX_LINK]
        bx      lr
        .ltorg
