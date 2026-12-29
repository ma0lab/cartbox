use std::time::Duration;

/// 今のスレッドを、`period` ごとに時間どおり動くようにする。
///
/// ふつうの優先度では、ほかのアプリが忙しいときに起きるのが遅れ、音が途切れる。
/// 失敗しても、元の優先度のまま動く。
#[cfg(target_os = "macos")]
pub fn keep_time(period: Duration) {
    use mach2::mach_init::mach_thread_self;
    use mach2::mach_port::mach_port_deallocate;
    use mach2::mach_time::mach_timebase_info;
    use mach2::thread_policy::{
        THREAD_TIME_CONSTRAINT_POLICY, THREAD_TIME_CONSTRAINT_POLICY_COUNT, thread_policy_set,
        thread_time_constraint_policy_data_t,
    };
    use mach2::traps::mach_task_self;

    let mut base = mach_timebase_info { numer: 0, denom: 0 };
    // SAFETY: 渡すのは、この関数の中だけで使う変数と、今のスレッド自身。
    unsafe {
        if mach_timebase_info(&mut base) != 0 {
            return;
        }
        // 単位を、ナノ秒からOSの時計の目盛りに直す。
        let ticks = |time: Duration| {
            let ticks = time.as_nanos() * u128::from(base.denom) / u128::from(base.numer);
            ticks as u32
        };
        let mut policy = thread_time_constraint_policy_data_t {
            period: ticks(period),
            computation: ticks(period / 2),
            constraint: ticks(period),
            preemptible: 1,
        };
        let thread = mach_thread_self();
        thread_policy_set(
            thread,
            THREAD_TIME_CONSTRAINT_POLICY,
            (&raw mut policy).cast(),
            THREAD_TIME_CONSTRAINT_POLICY_COUNT,
        );
        mach_port_deallocate(mach_task_self(), thread);
    }
}

#[cfg(not(target_os = "macos"))]
pub fn keep_time(_: Duration) {}
