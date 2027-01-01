//! 動画のファイルを作る、OS の機能。H.264 と AAC の mp4 にする。

use std::path::Path;

/// この OS で、動画を作れるか。
pub const IS_AVAILABLE: bool = cfg!(target_os = "macos");

#[cfg(target_os = "macos")]
pub use mac::Movie;
#[cfg(not(target_os = "macos"))]
pub use none::Movie;

/// 作る動画の形。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Format {
    /// 幅と高さ。どちらも偶数。
    pub size: [usize; 2],
    /// 音の、1秒あたりの数。左右を1組と数える。
    pub sample_rate: u32,
}

/// 1画面分を描く所。BGRA 各8ビットで、1行は `stride` バイト。
pub struct Canvas<'a> {
    pub pixels: &'a mut [u8],
    pub stride: usize,
}

#[cfg(target_os = "macos")]
mod mac {
    use std::collections::VecDeque;
    use std::ffi::c_void;
    use std::ptr::{NonNull, null, null_mut};
    use std::sync::mpsc::channel;
    use std::thread;
    use std::time::{Duration, Instant};

    use block2::RcBlock;
    use cartbox_text::text;
    use objc2::encode::{Encode, Encoding, RefEncode};
    use objc2::rc::{Allocated, Retained, autoreleasepool};
    use objc2::runtime::{AnyObject, NSObjectProtocol, ProtocolObject};
    use objc2::{ClassType, class, msg_send};
    use objc2_foundation::{
        NSActivityOptions, NSDictionary, NSError, NSNumber, NSProcessInfo, NSString, NSURL,
    };

    use super::{Canvas, Format, Path};

    /// 画質の上限。1秒あたりのビット数。動きの少ない画面では、これより小さくなる。
    const VIDEO_BITS: i32 = 20_000_000;
    const AUDIO_BITS: i32 = 192_000;
    /// 音は、どの機種でも、この速さにそろえる。
    const AUDIO_RATE: i32 = 48_000;
    /// 書き込みが追いつくのを待つ間隔。
    const WAIT: Duration = Duration::from_micros(500);
    /// これだけ待っても進まなければ、止まったとみなして、あきらめる。
    const LONGEST_WAIT: Duration = Duration::from_secs(10);
    /// 仕上げが終わるのを待つ長さの上限。長い動画では、時間がかかることがある。
    const LONGEST_FINISH: Duration = Duration::from_secs(300);
    /// 始めに、渡さずにためてよい画面の数。
    const FIRST_QUEUE: usize = 4;
    /// これだけ待っても進まなければ、OS が、画面か音の続きを待っているとみなす。
    const STARVED: Duration = Duration::from_millis(20);
    /// 続きを待っているときに、ためてよい画面の数。2秒ほど。細かく描いた画面は、1つで6MB ある。
    const LONGEST_QUEUE: usize = 120;

    /// AVAssetWriterStatusFailed。
    const FAILED: isize = 3;
    /// kCVPixelFormatType_32BGRA。
    const BGRA: i32 = i32::from_be_bytes(*b"BGRA");
    /// kAudioFormatLinearPCM。
    const LINEAR_PCM: u32 = u32::from_be_bytes(*b"lpcm");
    /// kAudioFormatMPEG4AAC。
    const AAC: i32 = i32::from_be_bytes(*b"aac ");
    /// kAudioFormatFlagIsSignedInteger と kAudioFormatFlagIsPacked。
    const SIGNED_AND_PACKED: u32 = 4 | 8;
    /// 左右の16ビット。
    const SAMPLE_SIZE: u32 = 4;

    /// 時刻。`value / timescale` 秒。
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct CMTime {
        value: i64,
        timescale: i32,
        flags: u32,
        epoch: i64,
    }

    // SAFETY: CoreMedia の `CMTime` と同じ並び。
    unsafe impl Encode for CMTime {
        const ENCODING: Encoding = Encoding::Struct(
            "?",
            &[i64::ENCODING, i32::ENCODING, u32::ENCODING, i64::ENCODING],
        );
    }

    #[repr(C)]
    struct AudioStreamBasicDescription {
        sample_rate: f64,
        format: u32,
        flags: u32,
        bytes_per_packet: u32,
        frames_per_packet: u32,
        bytes_per_frame: u32,
        channels: u32,
        bits_per_channel: u32,
        reserved: u32,
    }

    /// 中身を見ない、C の型。
    macro_rules! opaque {
        ($name:ident, $encoding:literal) => {
            #[repr(C)]
            struct $name([u8; 0]);

            // SAFETY: ポインターとしてだけ使う。
            unsafe impl RefEncode for $name {
                const ENCODING_REF: Encoding = Encoding::Pointer(&Encoding::Struct($encoding, &[]));
            }
        };
    }
    opaque!(CVBuffer, "__CVBuffer");
    opaque!(CMSampleBuffer, "opaqueCMSampleBuffer");
    opaque!(CVPixelBufferPool, "__CVPixelBufferPool");

    #[link(name = "AVFoundation", kind = "framework")]
    unsafe extern "C" {
        static AVFileTypeMPEG4: &'static NSString;
        static AVMediaTypeVideo: &'static NSString;
        static AVMediaTypeAudio: &'static NSString;
        static AVVideoCodecKey: &'static NSString;
        static AVVideoCodecTypeH264: &'static NSString;
        static AVVideoWidthKey: &'static NSString;
        static AVVideoHeightKey: &'static NSString;
        static AVVideoCompressionPropertiesKey: &'static NSString;
        static AVVideoAverageBitRateKey: &'static NSString;
        static AVVideoColorPropertiesKey: &'static NSString;
        static AVVideoColorPrimariesKey: &'static NSString;
        static AVVideoColorPrimaries_ITU_R_709_2: &'static NSString;
        static AVVideoTransferFunctionKey: &'static NSString;
        static AVVideoTransferFunction_ITU_R_709_2: &'static NSString;
        static AVVideoYCbCrMatrixKey: &'static NSString;
        static AVVideoYCbCrMatrix_ITU_R_709_2: &'static NSString;
        static AVFormatIDKey: &'static NSString;
        static AVSampleRateKey: &'static NSString;
        static AVNumberOfChannelsKey: &'static NSString;
        static AVEncoderBitRateKey: &'static NSString;
    }

    #[link(name = "CoreMedia", kind = "framework")]
    unsafe extern "C" {
        fn CMBlockBufferCreateWithMemoryBlock(
            allocator: *const c_void,
            memory: *mut c_void,
            length: usize,
            block_allocator: *const c_void,
            source: *const c_void,
            offset: usize,
            data_length: usize,
            flags: u32,
            out: *mut *mut c_void,
        ) -> i32;
        fn CMBlockBufferReplaceDataBytes(
            source: *const c_void,
            block: *mut c_void,
            offset: usize,
            length: usize,
        ) -> i32;
        fn CMAudioFormatDescriptionCreate(
            allocator: *const c_void,
            description: *const AudioStreamBasicDescription,
            layout_size: usize,
            layout: *const c_void,
            cookie_size: usize,
            cookie: *const c_void,
            extensions: *const c_void,
            out: *mut *mut c_void,
        ) -> i32;
        fn CMAudioSampleBufferCreateReadyWithPacketDescriptions(
            allocator: *const c_void,
            data: *mut c_void,
            format: *mut c_void,
            count: isize,
            time: CMTime,
            packets: *const c_void,
            out: *mut *mut CMSampleBuffer,
        ) -> i32;
    }

    #[link(name = "CoreVideo", kind = "framework")]
    unsafe extern "C" {
        static kCVPixelBufferPixelFormatTypeKey: &'static NSString;
        static kCVPixelBufferWidthKey: &'static NSString;
        static kCVPixelBufferHeightKey: &'static NSString;
        fn CVPixelBufferPoolCreatePixelBuffer(
            allocator: *const c_void,
            pool: *mut CVPixelBufferPool,
            out: *mut *mut CVBuffer,
        ) -> i32;
        fn CVPixelBufferLockBaseAddress(buffer: *mut CVBuffer, flags: u64) -> i32;
        fn CVPixelBufferUnlockBaseAddress(buffer: *mut CVBuffer, flags: u64) -> i32;
        fn CVPixelBufferGetBaseAddress(buffer: *mut CVBuffer) -> *mut u8;
        fn CVPixelBufferGetBytesPerRow(buffer: *mut CVBuffer) -> usize;
        fn CVPixelBufferGetHeight(buffer: *mut CVBuffer) -> usize;
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFRelease(object: *const c_void);
    }

    /// 捨てると、`CFRelease` する。
    struct Owned<T>(NonNull<T>);

    impl<T> Owned<T> {
        /// 作る関数を呼び、できたものを受け取る。失敗したときは、その番号を返す。
        fn create(create: impl FnOnce(*mut *mut T) -> i32) -> Result<Self, String> {
            let mut made = null_mut();
            let status = create(&mut made);
            NonNull::new(made)
                .filter(|_| status == 0)
                .map(Self)
                .ok_or_else(|| status.to_string())
        }

        fn get(&self) -> *mut T {
            self.0.as_ptr()
        }
    }

    impl<T> Drop for Owned<T> {
        fn drop(&mut self) {
            // SAFETY: 作った側の持ち分を、1回だけ返す。
            unsafe { CFRelease(self.0.as_ptr().cast()) }
        }
    }

    /// 作っている動画。途中で捨てたか失敗したときに、書きかけのファイルが残っていれば、作った側で消す。
    ///
    /// 時刻は、渡した音の長さで数える。画面と音がずれない。
    ///
    /// OS は、画面と音の片方が先に進みすぎると、もう片方の続きが届くまで受け取らない。
    /// 決まった順に渡すと、互いに待ち合って止まるので、ためておき、受け取れるほうから渡す。
    pub struct Movie<P> {
        /// まだ渡していない画面と、その時刻。
        pictures: VecDeque<(CMTime, P)>,
        /// まだ渡していない音と、その時刻。
        sounds: VecDeque<(CMTime, Vec<i16>)>,
        /// 渡さずにためてよい数。OS が続きを待つたびに増やす。
        depth: usize,
        /// 画面を描く。
        draw: Box<dyn FnMut(P, Canvas<'_>)>,
        writer: Retained<AnyObject>,
        video: Retained<AnyObject>,
        audio: Retained<AnyObject>,
        adaptor: Retained<AnyObject>,
        audio_format: Owned<c_void>,
        sample_rate: i32,
        /// 渡した音の数。左右を1組と数える。
        played: i64,
        is_finished: bool,
        /// 作っている間は、OS に、後ろに回ったアプリとして遅くさせない。
        activity: Retained<ProtocolObject<dyn NSObjectProtocol>>,
    }

    impl<P> Movie<P> {
        /// `path` に、新しいファイルを作る。`draw` は、[`Movie::add`] に渡した画面を描く。
        pub fn create(
            path: &Path,
            format: Format,
            draw: impl FnMut(P, Canvas<'_>) + 'static,
        ) -> Result<Self, String> {
            let path = path.to_str().ok_or_else(|| path.display().to_string())?;
            let audio_format = audio_format(format.sample_rate)?;
            let url = NSURL::fileURLWithPath(&NSString::from_str(path));
            // SAFETY: 引数と戻り値の型は、AVFoundation の文書のとおり。
            let (writer, video, audio, adaptor) = unsafe {
                let made: Allocated<AnyObject> = msg_send![class!(AVAssetWriter), alloc];
                let writer: Result<Retained<AnyObject>, Retained<NSError>> =
                    msg_send![made, initWithURL: &*url, fileType: AVFileTypeMPEG4, error: _];
                let writer = writer.map_err(|error| error.localizedDescription().to_string())?;
                let video = add_input(&writer, AVMediaTypeVideo, &video_settings(format.size));
                let audio = add_input(&writer, AVMediaTypeAudio, &audio_settings());
                let attributes = pixel_attributes(format.size);
                let adaptor: Retained<AnyObject> = msg_send![
                    class!(AVAssetWriterInputPixelBufferAdaptor),
                    assetWriterInputPixelBufferAdaptorWithAssetWriterInput: &*video,
                    sourcePixelBufferAttributes: &*attributes,
                ];
                (writer, video, audio, adaptor)
            };
            let options = NSActivityOptions::UserInitiated;
            let reason = NSString::from_str("Making a video");
            let activity =
                NSProcessInfo::processInfo().beginActivityWithOptions_reason(options, &reason);
            let movie = Self {
                pictures: VecDeque::new(),
                sounds: VecDeque::new(),
                depth: FIRST_QUEUE,
                draw: Box::new(draw),
                writer,
                video,
                audio,
                adaptor,
                audio_format,
                sample_rate: format.sample_rate.cast_signed(),
                played: 0,
                is_finished: false,
                activity,
            };
            // SAFETY: 上と同じ。
            unsafe {
                let is_started: bool = msg_send![&*movie.writer, startWriting];
                if !is_started {
                    return Err(movie.error());
                }
                let _: () = msg_send![&*movie.writer, startSessionAtSourceTime: movie.now()];
            }
            Ok(movie)
        }

        /// 1画面と、その間の音を足す。`samples` は、左右交互に並ぶ。
        pub fn add(&mut self, samples: &[i16], picture: P) -> Result<(), String> {
            let now = self.now();
            self.pictures.push_back((now, picture));
            if samples.len() >= 2 {
                self.sounds.push_back((now, samples.to_owned()));
            }
            self.played += (samples.len() / 2) as i64;
            if !self.send(self.depth, STARVED)? {
                // 次からは、これだけためてよいことにして、同じ所で待たない。
                self.depth = self.waiting().min(LONGEST_QUEUE);
                if !self.send(LONGEST_QUEUE, LONGEST_WAIT)? {
                    return Err(text!("film.stuck").to_owned());
                }
            }
            Ok(())
        }

        /// まだ渡していない、画面か音の数。
        fn waiting(&self) -> usize {
            self.pictures.len().max(self.sounds.len())
        }

        /// ためたものを、受け取れるほうから渡し、残りを `kept` までに減らす。
        /// `patience` だけ待っても進まなければ、残したまま `false` を返す。
        fn send(&mut self, kept: usize, patience: Duration) -> Result<bool, String> {
            let mut moved_at = Instant::now();
            loop {
                // 渡したものを、OS が使い終わるたびに片付ける。
                if autoreleasepool(|_| self.send_next())? {
                    moved_at = Instant::now();
                } else if self.waiting() <= kept {
                    return Ok(true);
                } else if moved_at.elapsed() < patience {
                    thread::sleep(WAIT);
                } else {
                    return Ok(false);
                }
            }
        }

        /// 受け取れるものを、1つずつ渡す。何も渡せなければ `false`。
        fn send_next(&mut self) -> Result<bool, String> {
            let mut is_sent = false;
            if !self.pictures.is_empty()
                && self.is_ready(&self.video)?
                && let Some(buffer) = self.new_buffer()?
                && let Some((time, picture)) = self.pictures.pop_front()
            {
                self.add_picture(time, picture, &buffer)?;
                is_sent = true;
            }
            if !self.sounds.is_empty()
                && self.is_ready(&self.audio)?
                && let Some((time, samples)) = self.sounds.pop_front()
            {
                self.add_sound(time, &samples)?;
                is_sent = true;
            }
            Ok(is_sent)
        }

        /// 最後まで書いて、ファイルを閉じる。
        pub fn finish(mut self) -> Result<(), String> {
            self.send_rest()?;
            let (sender, done) = channel();
            let block = RcBlock::new(move || {
                let _ = sender.send(());
            });
            // SAFETY: 引数と戻り値の型は、AVFoundation の文書のとおり。`block` は、終わるまで残る。
            let status: isize = unsafe {
                // 最後の画面も、その間の音と同じ長さだけ出す。
                let _: () = msg_send![&*self.writer, endSessionAtSourceTime: self.now()];
                let _: () = msg_send![&*self.writer, finishWritingWithCompletionHandler: &*block];
                if done.recv_timeout(LONGEST_FINISH).is_err() {
                    return Err(text!("film.stuck").to_owned());
                }
                msg_send![&*self.writer, status]
            };
            self.is_finished = true;
            if status == FAILED {
                return Err(self.error());
            }
            Ok(())
        }

        /// 残りを全部渡し、画面と音のそれぞれの終わりを伝える。
        fn send_rest(&mut self) -> Result<(), String> {
            let mut moved_at = Instant::now();
            let (mut has_pictures, mut has_sounds) = (true, true);
            loop {
                let is_sent = autoreleasepool(|_| self.send_next())?;
                // 片方の続きを待たせないよう、渡し終えたほうから伝える。
                for (is_open, is_empty, input) in [
                    (&mut has_pictures, self.pictures.is_empty(), &self.video),
                    (&mut has_sounds, self.sounds.is_empty(), &self.audio),
                ] {
                    if *is_open && is_empty {
                        *is_open = false;
                        // SAFETY: 引数と戻り値の型は、AVFoundation の文書のとおり。
                        let _: () = unsafe { msg_send![&**input, markAsFinished] };
                    }
                }
                if !has_pictures && !has_sounds {
                    return Ok(());
                }
                if is_sent {
                    moved_at = Instant::now();
                } else if moved_at.elapsed() >= LONGEST_WAIT {
                    return Err(text!("film.stuck").to_owned());
                } else {
                    thread::sleep(WAIT);
                }
            }
        }

        fn now(&self) -> CMTime {
            CMTime {
                value: self.played,
                timescale: self.sample_rate,
                // kCMTimeFlags_Valid。
                flags: 1,
                epoch: 0,
            }
        }

        /// 次を受け取れるか。もう書けなければ、失敗を返す。
        fn is_ready(&self, input: &AnyObject) -> Result<bool, String> {
            // SAFETY: 引数と戻り値の型は、AVFoundation の文書のとおり。
            let (is_ready, status): (bool, isize) = unsafe {
                (
                    msg_send![input, isReadyForMoreMediaData],
                    msg_send![&*self.writer, status],
                )
            };
            if status == FAILED {
                return Err(self.error());
            }
            Ok(is_ready)
        }

        /// 1画面分を描く所を借りる。空きが無ければ `None`。前のものを OS が使い終わると、また借りられる。
        fn new_buffer(&self) -> Result<Option<Owned<CVBuffer>>, String> {
            // SAFETY: 引数と戻り値の型は、文書のとおり。
            unsafe {
                let pool: *mut CVPixelBufferPool = msg_send![&*self.adaptor, pixelBufferPool];
                if pool.is_null() {
                    return Err(self.error());
                }
                let made =
                    Owned::create(|out| CVPixelBufferPoolCreatePixelBuffer(null(), pool, out));
                Ok(made.ok())
            }
        }

        fn add_picture(
            &mut self,
            time: CMTime,
            picture: P,
            buffer: &Owned<CVBuffer>,
        ) -> Result<(), String> {
            // SAFETY: 引数と戻り値の型は、文書のとおり。描いている間は、鍵を掛けたままにする。
            unsafe {
                let status = CVPixelBufferLockBaseAddress(buffer.get(), 0);
                if status != 0 {
                    return Err(status.to_string());
                }
                let stride = CVPixelBufferGetBytesPerRow(buffer.get());
                let length = stride * CVPixelBufferGetHeight(buffer.get());
                let start = CVPixelBufferGetBaseAddress(buffer.get());
                let canvas = Canvas {
                    pixels: std::slice::from_raw_parts_mut(start, length),
                    stride,
                };
                (self.draw)(picture, canvas);
                CVPixelBufferUnlockBaseAddress(buffer.get(), 0);
                let is_added: bool = msg_send![
                    &*self.adaptor,
                    appendPixelBuffer: buffer.get(),
                    withPresentationTime: time,
                ];
                is_added.then_some(()).ok_or_else(|| self.error())
            }
        }

        fn add_sound(&self, time: CMTime, samples: &[i16]) -> Result<(), String> {
            let count = samples.len() / 2;
            let length = count * SAMPLE_SIZE as usize;
            // SAFETY: 引数と戻り値の型は、文書のとおり。中身は、写し取られる。
            unsafe {
                let block = Owned::create(|out| {
                    CMBlockBufferCreateWithMemoryBlock(
                        null(),
                        null_mut(),
                        length,
                        null(),
                        null(),
                        0,
                        length,
                        // kCMBlockBufferAssureMemoryNowFlag。
                        1,
                        out,
                    )
                })?;
                let source = samples.as_ptr().cast();
                let status = CMBlockBufferReplaceDataBytes(source, block.get(), 0, length);
                if status != 0 {
                    return Err(status.to_string());
                }
                let buffer = Owned::create(|out| {
                    CMAudioSampleBufferCreateReadyWithPacketDescriptions(
                        null(),
                        block.get(),
                        self.audio_format.get(),
                        count as isize,
                        time,
                        null(),
                        out,
                    )
                })?;
                let is_added: bool = msg_send![&*self.audio, appendSampleBuffer: buffer.get()];
                is_added.then_some(()).ok_or_else(|| self.error())
            }
        }

        fn error(&self) -> String {
            // SAFETY: 引数と戻り値の型は、AVFoundation の文書のとおり。
            let error: Option<Retained<NSError>> = unsafe { msg_send![&*self.writer, error] };
            error.map_or_else(String::new, |error| {
                error.localizedDescription().to_string()
            })
        }
    }

    impl<P> Drop for Movie<P> {
        fn drop(&mut self) {
            if !self.is_finished {
                // SAFETY: 引数と戻り値の型は、AVFoundation の文書のとおり。失敗したあとは、何も起きない。
                let _: () = unsafe { msg_send![&*self.writer, cancelWriting] };
            }
            // SAFETY: 始めたときに受け取ったものを、1回だけ返す。
            unsafe { NSProcessInfo::processInfo().endActivity(&self.activity) };
        }
    }

    /// 動画に、画面か音を足す口を付ける。
    ///
    /// # Safety
    ///
    /// `writer` は、書き始める前の AVAssetWriter。`settings` は、`kind` に合うもの。
    unsafe fn add_input(
        writer: &AnyObject,
        kind: &NSString,
        settings: &NSDictionary<NSString, AnyObject>,
    ) -> Retained<AnyObject> {
        // SAFETY: 引数と戻り値の型は、AVFoundation の文書のとおり。
        unsafe {
            let input: Retained<AnyObject> = msg_send![
                class!(AVAssetWriterInput),
                assetWriterInputWithMediaType: kind,
                outputSettings: settings,
            ];
            let _: () = msg_send![&*input, setExpectsMediaDataInRealTime: false];
            let _: () = msg_send![writer, addInput: &*input];
            input
        }
    }

    fn dictionary(entries: &[(&NSString, &AnyObject)]) -> Settings {
        let (keys, values): (Vec<_>, Vec<_>) = entries.iter().copied().unzip();
        NSDictionary::from_slices(&keys, &values)
    }

    type Settings = Retained<NSDictionary<NSString, AnyObject>>;

    fn number(value: i32) -> Retained<NSNumber> {
        NSNumber::new_i32(value)
    }

    fn video_settings(size: [usize; 2]) -> Settings {
        let [width, height] = size.map(|length| number(length as i32));
        let bits = number(VIDEO_BITS);
        // SAFETY: どれも、変わらない文字列。
        unsafe {
            let quality = dictionary(&[(AVVideoAverageBitRateKey, bits.as_super().as_super())]);
            let colors = dictionary(
                &[
                    (AVVideoColorPrimariesKey, AVVideoColorPrimaries_ITU_R_709_2),
                    (
                        AVVideoTransferFunctionKey,
                        AVVideoTransferFunction_ITU_R_709_2,
                    ),
                    (AVVideoYCbCrMatrixKey, AVVideoYCbCrMatrix_ITU_R_709_2),
                ]
                .map(|(key, value)| (key, value.as_ref())),
            );
            dictionary(&[
                (AVVideoCodecKey, AVVideoCodecTypeH264.as_ref()),
                (AVVideoWidthKey, width.as_ref()),
                (AVVideoHeightKey, height.as_ref()),
                (AVVideoCompressionPropertiesKey, quality.as_ref()),
                (AVVideoColorPropertiesKey, colors.as_ref()),
            ])
        }
    }

    fn audio_settings() -> Settings {
        let [format, rate, channels, bits] = [AAC, AUDIO_RATE, 2, AUDIO_BITS].map(number);
        // SAFETY: どれも、変わらない文字列。
        unsafe {
            dictionary(&[
                (AVFormatIDKey, format.as_ref()),
                (AVSampleRateKey, rate.as_ref()),
                (AVNumberOfChannelsKey, channels.as_ref()),
                (AVEncoderBitRateKey, bits.as_ref()),
            ])
        }
    }

    fn pixel_attributes(size: [usize; 2]) -> Settings {
        let [width, height] = size.map(|length| number(length as i32));
        let format = number(BGRA);
        // SAFETY: どれも、変わらない文字列。
        unsafe {
            dictionary(&[
                (kCVPixelBufferPixelFormatTypeKey, format.as_ref()),
                (kCVPixelBufferWidthKey, width.as_ref()),
                (kCVPixelBufferHeightKey, height.as_ref()),
            ])
        }
    }

    fn audio_format(sample_rate: u32) -> Result<Owned<c_void>, String> {
        let description = AudioStreamBasicDescription {
            sample_rate: sample_rate.into(),
            format: LINEAR_PCM,
            flags: SIGNED_AND_PACKED,
            bytes_per_packet: SAMPLE_SIZE,
            frames_per_packet: 1,
            bytes_per_frame: SAMPLE_SIZE,
            channels: 2,
            bits_per_channel: 16,
            reserved: 0,
        };
        // SAFETY: 引数の型は、CoreMedia の文書のとおり。
        Owned::create(|out| unsafe {
            CMAudioFormatDescriptionCreate(null(), &description, 0, null(), 0, null(), null(), out)
        })
    }
}

#[cfg(not(target_os = "macos"))]
mod none {
    use super::{Canvas, Format, Path};

    /// この OS では、作れない。
    pub struct Movie<P>(std::convert::Infallible, std::marker::PhantomData<P>);

    impl<P> Movie<P> {
        pub fn create(
            _: &Path,
            _: Format,
            _: impl FnMut(P, Canvas<'_>) + 'static,
        ) -> Result<Self, String> {
            Err(String::new())
        }

        pub fn add(&mut self, _: &[i16], _: P) -> Result<(), String> {
            match self.0 {}
        }

        pub fn finish(self) -> Result<(), String> {
            match self.0 {}
        }
    }
}

#[cfg(all(test, target_os = "macos"))]
pub mod tests {
    use super::*;
    use cartbox_test_support::TestFolder;
    use std::fs;

    const FORMAT: Format = Format {
        size: [320, 288],
        // 48kHz ではない機種もある。
        sample_rate: 44_100,
    };

    /// 動画 `path` の長さ（秒）。
    pub fn seconds(path: &Path) -> f64 {
        let data = fs::read(path).unwrap();
        let header = data.windows(4).position(|four| four == b"mvhd").unwrap();
        let number = |place: usize| {
            let bytes = data[header + place..][..4].try_into().unwrap();
            f64::from(u32::from_be_bytes(bytes))
        };
        number(20) / number(16)
    }

    fn paint(level: u8, canvas: Canvas<'_>) {
        for line in canvas.pixels.chunks_exact_mut(canvas.stride) {
            line[..4 * FORMAT.size[0]].fill(level);
        }
    }

    #[test]
    fn pictures_and_sound_become_a_file() {
        let folder = TestFolder::new();
        let path = folder.path().join("a.mp4");
        let mut movie = Movie::create(&path, FORMAT, paint).unwrap();
        for index in 0..120 {
            let sound = [index * 100; 2 * 735];
            movie.add(&sound, index as u8).unwrap();
        }
        movie.finish().unwrap();
        let data = fs::read(&path).unwrap();
        for part in [b"ftyp", b"avc1", b"mp4a"] {
            assert!(data.windows(4).any(|four| four == part), "{part:?}");
        }
        // 1フレームが 735÷44100 秒なので、120フレームで2秒になる。
        assert!((seconds(&path) - 2.0).abs() < 0.02);
        // 前のファイルは、上書きしない。
        assert!(Movie::create(&path, FORMAT, paint).is_err());
    }

    #[test]
    fn unfinished_files_are_removed() {
        let folder = TestFolder::new();
        let path = folder.path().join("a.mp4");
        let mut movie = Movie::create(&path, FORMAT, paint).unwrap();
        for _ in 0..30 {
            movie.add(&[0; 2 * 735], 9).unwrap();
        }
        drop(movie);
        assert!(!path.exists());
        let missing = folder.path().join("無い/a.mp4");
        assert!(Movie::create(&missing, FORMAT, paint).is_err());
    }
}
