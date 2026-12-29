# PS1 の互換BIOSの、C で書けない部分。
#
# 公開されている資料（psx-spx の kernelbios）を元に書いた。
# 番地や並びのうち、資料に載っているものは、ゲームが当てにしているので変えない。

.set noreorder
.set noat
.set nomacro

.macro set_address register, symbol
    lui \register, %hi(\symbol)
    addiu \register, \register, %lo(\symbol)
.endm

# 例外の前後で、いまのスレッドに残すレジスタの並び。kernel.h の Thread と合わせる。
.macro each_thread_register operation
    \operation $a0, 0x10($k0)
    \operation $a1, 0x14($k0)
    \operation $a2, 0x18($k0)
    \operation $a3, 0x1C($k0)
    \operation $t0, 0x20($k0)
    \operation $t1, 0x24($k0)
    \operation $t2, 0x28($k0)
    \operation $t3, 0x2C($k0)
    \operation $t4, 0x30($k0)
    \operation $t5, 0x34($k0)
    \operation $t6, 0x38($k0)
    \operation $t7, 0x3C($k0)
    \operation $s0, 0x40($k0)
    \operation $s1, 0x44($k0)
    \operation $s2, 0x48($k0)
    \operation $s3, 0x4C($k0)
    \operation $s4, 0x50($k0)
    \operation $s5, 0x54($k0)
    \operation $s6, 0x58($k0)
    \operation $s7, 0x5C($k0)
    \operation $t8, 0x60($k0)
    \operation $t9, 0x64($k0)
    \operation $k1, 0x6C($k0)
    \operation $gp, 0x70($k0)
    \operation $sp, 0x74($k0)
    \operation $fp, 0x78($k0)
.endm

# kernel.h の State の並び。
.macro each_state_register operation
    \operation $ra, 0x00($a0)
    \operation $sp, 0x04($a0)
    \operation $fp, 0x08($a0)
    \operation $s0, 0x0C($a0)
    \operation $s1, 0x10($a0)
    \operation $s2, 0x14($a0)
    \operation $s3, 0x18($a0)
    \operation $s4, 0x1C($a0)
    \operation $s5, 0x20($a0)
    \operation $s6, 0x24($a0)
    \operation $s7, 0x28($a0)
    \operation $gp, 0x2C($a0)
.endm

# 電源を入れたときに動く部分。BFC00000h に置く。
.section .reset, "ax"
reset:
    # 外側の装置の待ち時間と、メモリの大きさ。
    lui $t0, 0x1F80
    lui $t1, 0xBFC0
    ori $t1, $t1, (waits - reset)
    addiu $t2, $zero, 9
1:  lw $t3, 0($t1)
    addiu $t1, $t1, 4
    sw $t3, 0x1000($t0)
    addiu $t2, $t2, -1
    bnez $t2, 1b
    addiu $t0, $t0, 4
    lui $t0, 0x1F80
    addiu $t3, $zero, 0xB88
    sw $t3, 0x1060($t0)
    # 割り込みを全部止める。
    sw $zero, 0x1074($t0)
    sw $zero, 0x1070($t0)

    # 残りを RAM へ写し、そのあとの変数を0にする。
    lui $t0, 0xBFC0
    ori $t0, $t0, 0x200
    lui $t1, 0xA000
    ori $t1, $t1, 0x500
    set_address $t2, kernel_end
    lui $t3, 0x2000
    or $t2, $t2, $t3
    set_address $t4, bss_end
    or $t4, $t4, $t3
1:  lw $t5, 0($t0)
    addiu $t0, $t0, 4
    addiu $t1, $t1, 4
    bne $t1, $t2, 1b
    sw $t5, -4($t1)
1:  addiu $t1, $t1, 4
    bne $t1, $t4, 1b
    sw $zero, -4($t1)

    # GTE だけを使えるようにする。
    lui $t0, 0x4000
    mtc0 $t0, $12
    set_address $t0, flush_cache
    jalr $t0
    nop
    lui $sp, 0x801F
    ori $sp, $sp, 0xFF00
    addu $fp, $sp, $zero
    addu $gp, $zero, $zero
    set_address $t0, boot
    jr $t0
    nop

waits:
    .word 0x1F000000, 0x1F802000, 0x0013243F, 0x00003022, 0x0013243F
    .word 0x200931E1, 0x00020843, 0x00070777, 0x00031125

    .org 0x100
    # 日付は、本体のものと同じにする。機能の違いを、この値で見分けるゲームがある。
    .globl kernel_date
kernel_date:
    .word 0x19951204
    .word 0
    .globl kernel_version
kernel_version:
    .asciz "CARTBOX compatible BIOS"
    # RAM の準備ができる前の例外。
    .org 0x180
1:  b 1b
    nop
    .org 0x200

# ここから先は、80000500h に写してから動かす。
.text
.globl call_a
call_a:
    sll $t1, $t1, 2
    lw $t2, 0x200($t1)
    nop
    jr $t2
    nop
call_b:
    sll $t1, $t1, 2
    lw $t2, 0x874($t1)
    nop
    jr $t2
    nop
call_c:
    sll $t1, $t1, 2
    lw $t2, 0x674($t1)
    nop
    jr $t2
    nop

# A0h・B0h・C0h に、順に置く4命令ずつ。
    .globl call_vectors
call_vectors:
    addiu $t0, $zero, %lo(call_a)
    jr $t0
    nop
    nop
    addiu $t0, $zero, %lo(call_b)
    jr $t0
    nop
    nop
    addiu $t0, $zero, %lo(call_c)
    jr $t0
    nop
    nop

# 80h に置く4命令。0番地にも同じものを置く。0番地を読んでしまうゲームが、この値を当てにしている。
    .globl exception_vector
exception_vector:
    lui $k0, 0
    addiu $k0, $k0, 0xC80
    jr $k0
    nop

# C(nn) の表。80h から先が、B(nn) の表と重なる。
    .org 0x674 - 0x500
    .globl c_table
c_table:
    .word enqueue_root_counters, enqueue_syscall, enqueue_handler, dequeue_handler
    .word free_event_slot, free_thread_slot, 0xC80, install_exception_vector
    .word init_kernel_memory, return_zero, set_counter_clear, system_error
    .word enqueue_default_interrupt, set_interrupt_clear, return_zero, return_zero
    .word return_zero, return_zero, return_zero, return_zero
    .word return_zero, return_zero, return_zero, return_zero
    .word return_zero, system_error, set_card_find_mode, return_zero
    .word return_zero, get_card_find_mode

    .org 0x874 - 0x500
    .globl b_table
b_table:
    # 00
    .word allocate_kernel_memory, free_memory, init_timer, get_timer
    .word enable_timer_interrupt, disable_timer_interrupt, restart_timer, deliver_event
    .word open_event, close_event, wait_event, test_event
    .word enable_event, disable_event, open_thread, close_thread
    # 10
    .word change_to_thread, 0, init_pads, start_pads
    .word stop_pads, init_pads_simple, read_pads_simple, return_from_exception
    .word reset_exit, hook_exit, system_error, system_error
    .word system_error, system_error, system_error, system_error
    # 20
    .word undeliver_event, system_error, system_error, system_error
    .word 0, 0, 0, 0
    .word 0, 0, system_error, system_error
    .word 0, 0, 0, 0
    # 30
    .word 0, 0, open_file, seek_file
    .word read_file, write_file, close_file, control_file
    .word system_error, is_terminal, read_file_character, write_file_character
    .word return_error, put_character, get_line, put_text
    # 40
    .word change_folder, format_device, find_first_file, find_next_file
    .word rename_file, erase_file, restore_file, add_device
    .word remove_device, return_zero, init_cards, start_pads
    .word stop_pads, check_card, write_card, read_card
    # 50
    .word accept_new_card, get_font_address, system_error, get_font_offset
    .word get_last_error, get_file_error, get_c_table, get_b_table
    .word get_card_port, test_device, system_error, change_clear_pad
    .word get_card_status, wait_for_card

# 例外が起きると、ここに来る。ゲームが書き換えるので、並びを変えない。
#
# はじめの14命令は、古い本体の不具合を直すためにゲームが上書きするものと同じ。
# 70h と 80h の4命令ずつは、ゲームが自分の処理を差し込むために空けてある。
    .org 0xC80 - 0x500
exception_handler:
    nop
    nop
    addiu $k0, $zero, 0x100
    lw $k0, 8($k0)
    nop
    lw $k0, 0($k0)
    nop
    addi $k0, $k0, 8
    sw $at, 0x04($k0)
    sw $v0, 0x08($k0)
    sw $v1, 0x0C($k0)
    sw $ra, 0x7C($k0)
    mfc0 $v0, $13
    nop
    # GTE の計算は、割り込みと同時でも実行されている。戻ったときに、もう一度実行しない。
    mfc0 $v1, $14
    andi $v0, $v0, 0x7C
    bnez $v0, 1f
    nop
    lw $v0, 0($v1)
    nop
    srl $v0, $v0, 25
    xori $v0, $v0, 0x25
    bnez $v0, 1f
    nop
    addiu $v1, $v1, 4
1:  sw $v1, 0x80($k0)
    nop
    nop
    .org 0xCF0 - 0x500
    nop
    nop
    nop
    nop
    nop
    nop
    nop
    nop
    each_thread_register sw
    mfhi $t0
    mflo $t1
    sw $t0, 0x84($k0)
    sw $t1, 0x88($k0)
    mfc0 $t0, $12
    mfc0 $t1, $13
    sw $t0, 0x8C($k0)
    sw $t1, 0x90($k0)
    set_address $sp, (exception_stack_top - 16)
    set_address $t0, handle_exception
    jr $t0
    nop

# いまのスレッドの状態を全部戻して、例外の前のところへ戻る。
    .globl return_from_exception
return_from_exception:
    addiu $k0, $zero, 0x100
    lw $k0, 8($k0)
    nop
    lw $k0, 0($k0)
    nop
    addiu $k0, $k0, 8
    lw $t0, 0x84($k0)
    lw $t1, 0x88($k0)
    lw $t2, 0x8C($k0)
    mthi $t0
    mtlo $t1
    mtc0 $t2, $12
    lw $at, 0x04($k0)
    lw $v0, 0x08($k0)
    lw $v1, 0x0C($k0)
    each_thread_register lw
    lw $ra, 0x7C($k0)
    lw $k0, 0x80($k0)
    nop
    jr $k0
    # rfe。clang が知らないので、値で書く。
    .word 0x42000010

# 割り込みを止める。受け付けていたら1を返す。
#
# 割り込みの処理の中からも呼ばれる。そこで syscall を使うと、残してあるレジスタを
# 上書きして戻れなくなるので、SR を直接書く。
    .globl enter_critical_section
enter_critical_section:
    mfc0 $t0, $12
    addiu $t1, $zero, 0x401
    and $v0, $t0, $t1
    subu $t0, $t0, $v0
    mtc0 $t0, $12
    xor $v0, $v0, $t1
    jr $ra
    sltiu $v0, $v0, 1

    .globl exit_critical_section
exit_critical_section:
    mfc0 $t0, $12
    nop
    ori $t0, $t0, 0x401
    mtc0 $t0, $12
    jr $ra
    nop

    .globl switch_thread
switch_thread:
    addu $a1, $a0, $zero
    addiu $a0, $zero, 3
    syscall
    jr $ra
    nop

    .globl save_state
save_state:
    each_state_register sw
    jr $ra
    addu $v0, $zero, $zero

    .globl restore_state
restore_state:
    each_state_register lw
    jr $ra
    addu $v0, $a1, $zero

# 読み込んだプログラムを始める。戻ってきたら1を返す。
#
# a0 は、実行ファイルの 10h からの写し。後ろの空きに、いまのレジスタを残す。
    .globl execute
execute:
    sw $ra, 0x28($a0)
    sw $sp, 0x2C($a0)
    sw $fp, 0x30($a0)
    sw $gp, 0x34($a0)
    sw $s0, 0x38($a0)
    addu $s0, $a0, $zero
    lw $t0, 0x18($s0)
    lw $t1, 0x1C($s0)
    nop
    addu $t1, $t1, $t0
1:  sltu $t2, $t0, $t1
    beqz $t2, 2f
    nop
    sw $zero, 0($t0)
    b 1b
    addiu $t0, $t0, 4
2:  lw $t0, 0x20($s0)
    lw $t1, 0x24($s0)
    beqz $t0, 3f
    addu $t0, $t0, $t1
    addu $sp, $t0, $zero
    addu $fp, $t0, $zero
3:  lw $t0, 0x00($s0)
    lw $gp, 0x04($s0)
    addu $a0, $a1, $zero
    jalr $t0
    addu $a1, $a2, $zero
    lw $ra, 0x28($s0)
    lw $sp, 0x2C($s0)
    lw $fp, 0x30($s0)
    lw $gp, 0x34($s0)
    lw $s0, 0x38($s0)
    jr $ra
    addiu $v0, $zero, 1

# 命令のキャッシュを空にする。その間は、キャッシュを通さない番地で動く。
    .globl flush_cache
flush_cache:
    set_address $t0, 1f
    lui $t1, 0x2000
    or $t0, $t0, $t1
    mfc0 $t5, $12
    jr $t0
    nop
1:  mtc0 $zero, $12
    lui $t0, 0xFFFE
    # 書き込みが、行の印に届く設定。
    addiu $t1, $zero, 0x804
    sw $t1, 0x130($t0)
    lui $t1, 1
    mtc0 $t1, $12
    nop
    nop
    addu $t2, $zero, $zero
    addiu $t3, $zero, 0x1000
2:  sw $zero, 0($t2)
    addiu $t2, $t2, 0x10
    bne $t2, $t3, 2b
    nop
    mtc0 $zero, $12
    nop
    nop
    ori $t1, $t1, 0xE988
    sw $t1, 0x130($t0)
    mtc0 $t5, $12
    nop
    jr $ra
    nop

# はじめの2命令から、設定の置き場の番地を読み取るゲームがある。
    .globl get_configuration
get_configuration:
    lui $v0, %hi(configuration + 8)
    lw $v0, %lo(configuration + 8)($v0)
    set_address $v1, configuration
    sw $v0, 0($a2)
    lw $v0, 4($v1)
    lw $v1, 0($v1)
    sw $v0, 0($a0)
    jr $ra
    sw $v1, 0($a1)

# 文字を1つ、B(3Dh) に渡す。ゲームが差しかえていれば、そちらが呼ばれる。
    .globl emit_character
emit_character:
    addiu $t2, $zero, 0xB0
    jr $t2
    addiu $t1, $zero, 0x3D

    .globl system_error
system_error:
1:  b 1b
    nop

# B(5Bh)。ゲームは、ここからのずれで、本体の BIOS の中を書き換える。
# そのほとんどは、この BIOS に無い不具合を直すものなので、空けておくだけでよい。
    .balign 16
    .globl change_clear_pad
change_clear_pad:
    j set_pad_clear
    nop
    # 0で埋められたら、V-Blank の要求を消さない。
    .org change_clear_pad + 0x62C
    .globl pad_clear_code
pad_clear_code:
    .word 1
    .org change_clear_pad + 0x7A0
    j set_pad_output
    nop
    .org change_clear_pad + 0x884
    j enable_pads
    nop
    .org change_clear_pad + 0x894
    j disable_pads
    nop
    .org change_clear_pad + 0x1990

.section .rodata
# 200h に写す、A(nn) の表。
    .globl a_table
a_table:
    # 00
    .word open_file, seek_file, read_file, write_file
    .word close_file, control_file, system_error, is_terminal
    .word read_file_character, write_file_character, to_digit, system_error
    .word text_to_unsigned, text_to_signed, absolute, absolute
    # 10
    .word text_to_integer, text_to_integer, text_to_integer_end, save_state
    .word restore_state, append_text, append_text_limited, compare_text
    .word compare_text_limited, copy_text, copy_text_limited, text_length
    .word find_first, find_last, find_first, find_last
    # 20
    .word find_any, count_listed, count_unlisted, next_token
    .word find_text, to_upper, to_lower, copy_from
    .word clear_memory, compare_memory, memcpy, memset
    .word memmove, compare_memory, find_byte, random
    # 30
    .word seed_random, sort, system_error, allocate_memory
    .word free_memory, search_linear, search_sorted, allocate_cleared
    .word reallocate, init_heap, system_error, return_error
    .word put_character, get_line, put_text, print
    # 40
    .word system_error, load_information, load_program, execute
    .word flush_cache, install_call_vectors, send_picture, send_picture_by_dma
    .word send_video_control, send_video_command, send_video_commands, send_video_list
    .word stop_video_dma, get_video_status, wait_for_video, system_error
    # 50
    .word system_error, load_and_execute, system_error, system_error
    .word init_disc, forget_cards, stop_disc_jobs, return_zero
    .word return_zero, return_zero, return_zero, return_zero
    .word return_zero, return_zero, return_zero, open_disc_file
    # 60
    .word read_disc_file, close_disc_file, find_first_disc_file, find_next_disc_file
    .word change_disc_folder, open_card_file, read_card_file, write_card_file
    .word return_zero, find_first_card_file, find_next_card_file, erase_card_file
    .word restore_card_file, format_card, rename_card_file, return_zero
    # 70
    .word forget_cards, init_disc, stop_disc_jobs, return_zero
    .word return_zero, return_zero, return_zero, return_zero
    .word seek_in_background, return_zero, return_zero, return_zero
    .word get_status_in_background, return_zero, read_in_background, return_zero
    # 80
    .word return_zero, set_mode_in_background, return_zero, return_zero
    .word return_zero, return_zero, return_zero, return_zero
    .word return_zero, return_zero, return_zero, return_zero
    .word return_zero, return_zero, return_zero, return_zero
    # 90
    .word return_zero, return_zero, return_zero, return_zero
    .word get_disc_error, return_zero, return_zero, return_zero
    .word return_zero, return_zero, system_error, system_error
    .word set_configuration, get_configuration, return_zero, set_memory_size
    # A0
    .word reboot, system_error, return_zero, return_zero
    .word get_file_lba, read_disc, get_disc_status, return_zero
    .word return_zero, return_zero, return_zero, check_card_in_background
    .word load_card_in_background, set_card_auto_format, return_zero, clear_new_card
    # B0
    .word return_zero, return_zero, system_error, return_zero
    .word get_system_information, 0, 0, 0
    .word 0, 0, 0, 0
    .word 0, 0, 0, 0

.section .bss
    .balign 8
    .space 0x1000
    .globl exception_stack_top
exception_stack_top:
