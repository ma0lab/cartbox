use super::*;

const VOICE: u32 = START;
const IS_ON: u16 = CONTROL_ON | CONTROL_UNMUTED;
/// 同じ値が続き、いつまでもくり返すまとまり。
const LOOPED: [u16; 8] = [
    0x0700, 0x7777, 0x7777, 0x7777, 0x7777, 0x7777, 0x7777, 0x7777,
];

fn transfer_mode(transfer: Transfer) -> u16 {
    (transfer as u16) << 4
}

fn advance(audio: &mut Audio, count: usize) {
    (0..count).for_each(|_| audio.advance([0; 2]));
}

/// `address` に手で送る。
fn upload(audio: &mut Audio, address: u16, data: &[u16]) {
    let control = audio.register(CONTROL);
    audio.write(TRANSFER_ADDRESS, address);
    for part in data.chunks(QUEUE) {
        for value in part {
            audio.write(TRANSFER_DATA, *value);
        }
        audio.write(CONTROL, control | transfer_mode(Transfer::Manual));
        advance(audio, 2);
        assert_eq!(audio.read(STATUS, 0) & STATUS_BUSY, 0);
    }
    audio.write(CONTROL, control);
    advance(audio, 1);
}

/// 録音を1つ入れて、`voice` 番の音を鳴らし始めたところ。
fn playing(voice: u32) -> Audio {
    let mut audio = Audio::default();
    audio.write(CONTROL, IS_ON);
    upload(&mut audio, 0x200, &LOOPED);
    let base = VOICE + 0x10 * voice;
    for (register, value) in [0x3FFF, 0x2000, 0x1000, 0x200, 0x000F]
        .into_iter()
        .enumerate()
    {
        audio.write(base + 2 * register as u32, value);
    }
    audio.write(MAIN_VOLUME, 0x3FFF);
    audio.write(MAIN_VOLUME + 2, 0x3FFF);
    audio.write(KEY_ON + 2 * (voice / 16), 1 << (voice % 16));
    audio
}

/// 最後に出た、左右のサンプル。
fn last(audio: &Audio) -> [i16; 2] {
    *audio.samples().last_chunk().unwrap()
}

#[test]
fn voices_are_heard_at_their_volumes() {
    for voice in [0, 15, 16, 23] {
        let mut audio = playing(voice);
        advance(&mut audio, 40);
        let [left, right] = last(&audio);
        assert!((0x6F00..=0x7000).contains(&left), "{voice} {left:x}");
        assert!((left / 2 - right).abs() < 4, "{voice} {right:x}");
        assert_eq!(audio.read(CURRENT_VOLUMES + 4 * voice, 0), 0x7FFE);
        assert_eq!(audio.read(CURRENT_VOLUMES + 4 * voice + 2, 0), 0x4000);
        assert_eq!(audio.read(CURRENT_MAIN_VOLUME, 0), 0x7FFE);
        assert_eq!(audio.samples().len() % 2, 0);
    }
}

#[test]
fn muted_and_stopped_voices_are_silent() {
    let mut audio = playing(0);
    advance(&mut audio, 40);
    audio.write(CONTROL, CONTROL_ON);
    advance(&mut audio, 1);
    assert_eq!(last(&audio), [0; 2]);
    audio.write(CONTROL, IS_ON);
    advance(&mut audio, 1);
    assert_ne!(last(&audio), [0; 2]);
    // 部品ごと止めると、また動かしても続きは鳴らない。
    audio.write(CONTROL, 0);
    audio.write(CONTROL, IS_ON);
    advance(&mut audio, 1);
    assert_eq!(last(&audio), [0; 2]);
}

#[test]
fn end_marks_are_kept_until_the_next_start() {
    let mut audio = playing(17);
    advance(&mut audio, 27);
    assert_eq!(audio.read(ENDED + 2, 0) & 2, 0);
    advance(&mut audio, 2);
    assert_eq!(audio.read(ENDED + 2, 0) & 2, 2);
    audio.write(KEY_ON + 2, 2);
    advance(&mut audio, 1);
    assert_eq!(audio.read(ENDED + 2, 0) & 2, 0);
}

#[test]
fn disc_sound_is_mixed_while_voices_are_muted() {
    let mut audio = Audio::default();
    audio.write(MAIN_VOLUME, 0x3FFF);
    audio.write(MAIN_VOLUME + 2, 0x3FFF);
    audio.write(DISC_VOLUME, 0x7FFF);
    audio.write(DISC_VOLUME + 2, 0x4000);
    audio.advance([0x1000, 0x1000]);
    assert_eq!(last(&audio), [0; 2]);
    audio.write(CONTROL, CONTROL_DISC);
    audio.advance([0x1000, 0x1000]);
    let [left, right] = last(&audio);
    assert!((0xFFC..=0x1000).contains(&left), "{left:x}");
    assert!((0x7FC..=0x800).contains(&right), "{right:x}");
}

#[test]
fn interrupt_comes_once_when_the_watched_address_is_used() {
    let mut audio = playing(0);
    audio.write(WATCHED, 0x200);
    advance(&mut audio, 40);
    assert!(!audio.take_request());
    audio.write(CONTROL, IS_ON | CONTROL_INTERRUPT);
    advance(&mut audio, 40);
    assert!(audio.take_request());
    assert_ne!(audio.read(STATUS, 0) & STATUS_INTERRUPT, 0);
    advance(&mut audio, 40);
    assert!(!audio.take_request());
    audio.write(CONTROL, IS_ON);
    assert_eq!(audio.read(STATUS, 0) & STATUS_INTERRUPT, 0);
    audio.write(CONTROL, IS_ON | CONTROL_INTERRUPT);
    advance(&mut audio, 40);
    assert!(audio.take_request());
}

#[test]
fn recent_sound_is_kept_in_memory() {
    let mut audio = Audio::default();
    audio.write(CONTROL, CONTROL_ON | CONTROL_INTERRUPT);
    // 右側の後ろ半分の先頭。
    audio.write(
        WATCHED,
        ((CAPTURE_LENGTH + CAPTURE_LENGTH / 2) / UNIT) as u16,
    );
    for index in 0..CAPTURE_LENGTH as i16 / 2 {
        assert_eq!(audio.read(STATUS, 0) & STATUS_SECOND_HALF, 0);
        audio.advance([index, -index]);
    }
    assert!(!audio.take_request());
    assert_ne!(audio.read(STATUS, 0) & STATUS_SECOND_HALF, 0);
    audio.advance([0; 2]);
    assert!(audio.take_request());
    assert_eq!(audio.memory.peek(5), 5);
    assert_eq!(audio.memory.peek(CAPTURE_LENGTH + 5), -5);
}

#[test]
fn memory_is_reached_by_hand_and_by_dma() {
    let mut audio = Audio::default();
    let data: Vec<u16> = (0..40).collect();
    upload(&mut audio, 0x1000, &data);
    audio.write(TRANSFER_ADDRESS, 0x1001);
    audio.write(CONTROL, transfer_mode(Transfer::DmaRead));
    // すぐ受け取れるが、状態に出るのは次のサンプル。
    assert!(audio.requests_dma(0));
    assert_eq!(audio.read(STATUS, 0), STATUS_DMA | STATUS_DMA_READ);
    advance(&mut audio, 1);
    assert_eq!(audio.read(STATUS, 0), 0x30 | STATUS_DMA | STATUS_DMA_READ);
    audio.start_transfer(16, 100);
    assert_eq!(audio.read_word(), 0x0005_0004);
    assert_eq!(audio.read(STATUS, 100), 0x30 | STATUS_BUSY);
    // 片づく前に、次を受け取る。
    let next = audio.ready_at();
    assert_eq!(next, 100 + 8 * 64);
    assert!(!audio.requests_dma(next - 1));
    assert!(audio.requests_dma(next));
    assert_ne!(audio.read(STATUS, next) & STATUS_BUSY, 0);
    audio.start_transfer(16, next);
    assert_eq!(audio.ready_at(), next + 16 * 64);
    assert_eq!(audio.read(STATUS, 100 + 32 * 64) & STATUS_BUSY, 0);

    audio.write(CONTROL, transfer_mode(Transfer::DmaWrite));
    audio.write(TRANSFER_ADDRESS, 0xFFFF);
    advance(&mut audio, 1);
    // メモリの終わりから、先頭に続く。
    for word in 0..4 {
        audio.write_word(word << 16 | 0x1234);
    }
    assert_eq!(audio.memory.peek(memory::SIZE - 4), 0x1234);
    assert_eq!(audio.memory.peek(3), 3);
}

#[test]
fn noise_replaces_the_recording() {
    let mut audio = playing(0);
    audio.write(CONTROL, IS_ON | 15 << 10);
    audio.write(NOISY, 1);
    // 新しい速さは、前の速さでの1回分が終わってから効く。
    advance(&mut audio, 0x8000);
    audio.clear_samples();
    advance(&mut audio, 100);
    let samples = audio.samples().as_chunks::<2>().0;
    let changes = samples.windows(2).filter(|pair| pair[0] != pair[1]);
    assert!(changes.count() > 90);
}

#[test]
fn only_chosen_voices_reach_the_reverb() {
    let echo = |chosen: u16| {
        let mut audio = playing(0);
        // 入ってきた音を、そのまま少しあとに出す設定。
        for (register, value) in [
            (2, 0x7FFF),
            (3, 0x7FFF),
            (10, 1),
            (11, 0x100),
            (12, 1),
            (13, 0x100),
        ] {
            audio.write(REVERB + 2 * register, value);
        }
        audio.write(REVERB + 60, 0x7FFF);
        audio.write(REVERB + 62, 0x7FFF);
        audio.write(REVERB_START, 0xF000);
        audio.write(REVERB_VOLUME, 0x7FFF);
        audio.write(CONTROL, IS_ON | CONTROL_REVERB);
        audio.write(REVERBERATED, chosen);
        // 残響だけを聞く。
        advance(&mut audio, 60);
        let dry = i32::from(audio.voices[0].output);
        i32::from(last(&audio)[0]) - dry
    };
    assert!(echo(0).abs() < 8);
    assert_ne!(echo(1), 0);
}
