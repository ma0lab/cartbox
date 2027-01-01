//! PS1 の CPU（R3000A）。
//!
//! 時間はクロック単位。1命令に1クロックかかり、メモリを待つ分は [`Bus`] が足す。

mod cache;
pub mod cop0;
mod execute;
pub mod gte;

use cache::Cache;
use cop0::Cop0;
use gte::Gte;
use gte::exact::Exact;

/// 電源を入れたときに、最初に実行する番地。
const RESET: u32 = 0xBFC0_0000;
/// キャッシュの設定。CPU の中にある。
const CACHE_CONTROL: u32 = 0xFFFE_0130;

/// 一度に読み書きする大きさ。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Size {
    Byte,
    Half,
    /// 4バイトの中の、続いた3バイト。そろっていない番地を読み書きする命令だけが使う。
    Triple,
    Word,
}

impl Size {
    fn of(bytes: u32) -> Self {
        match bytes {
            1 => Self::Byte,
            2 => Self::Half,
            3 => Self::Triple,
            _ => Self::Word,
        }
    }

    pub fn bytes(self) -> u32 {
        match self {
            Self::Byte => 1,
            Self::Half => 2,
            Self::Triple => 3,
            Self::Word => 4,
        }
    }

    /// 読み書きする部分が1の値。
    pub fn mask(self) -> u32 {
        execute::low_bytes(self.bytes())
    }

    /// `address` が、この大きさにそろっているか。
    fn is_aligned(self, address: u32) -> bool {
        match self {
            Self::Triple => address & 3 <= 1,
            _ => address.is_multiple_of(self.bytes()),
        }
    }
}

/// 何も無い番地を使った。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BusError;

/// CPU から見た外側。番地は、`size` の大きさにそろえて渡す。
pub trait Bus {
    /// 続いた命令をまとめて読む。失敗したときは、`words` を変えない。
    fn fetch(&mut self, address: u32, words: &mut [u32]) -> Result<(), BusError>;
    /// 使わない上のビットは、何でもよい。
    fn read(&mut self, address: u32, size: Size) -> Result<u32, BusError>;
    /// `value` には、小さい大きさでもレジスタの32ビットをそのまま渡す。
    /// 周辺の装置には、大きさに関係なく全部を受け取るものがある。
    fn write(&mut self, address: u32, size: Size, value: u32) -> Result<(), BusError>;
    /// メモリを使わずに `cycles` クロック進める。
    fn idle(&mut self, cycles: u32);
    /// 電源を入れてからのクロック数。
    fn clock(&self) -> u64;
    /// `time` になるまで進める。もう過ぎていれば、何もしない。
    fn wait_until(&mut self, time: u64) {
        self.idle(time.saturating_sub(self.clock()) as u32);
    }
    /// 端数まで求めた頂点の位置を追っているか。
    fn tracks_exact(&self) -> bool {
        false
    }
    /// `address` の値の、端数まで求めた位置。
    fn exact(&self, _address: u32) -> Exact {
        Exact::default()
    }
    /// `address` に書く値に、端数まで求めた位置を添える。
    fn set_exact(&mut self, _address: u32, _exact: Exact) {}
    /// 割り込みを求めている装置があるか。
    fn has_interrupt(&self) -> bool;
}

/// 命令を最後まで実行できなかった理由と、割り込み。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Exception {
    Interrupt,
    /// そろっていないか、使えない番地。
    LoadAddress(u32),
    StoreAddress(u32),
    FetchBus,
    DataBus,
    Syscall,
    Break,
    ReservedInstruction,
    CoprocessorUnusable,
    Overflow,
}

/// 飛び先。分岐の次の命令を実行し終えてから移る。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Branch {
    /// 前の命令が分岐だった。
    pub is_slot: bool,
    pub is_taken: bool,
    pub target: u32,
}

/// 読んだ値。次の命令が終わってからレジスタに入る。`register` が0なら、何も無い。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Load {
    pub register: usize,
    pub value: u32,
}

#[derive(Debug, Clone)]
pub struct Cpu {
    pub r: [u32; 32],
    pub hi: u32,
    pub lo: u32,
    /// 次に実行する命令の番地。
    pub pc: u32,
    pub branch: Branch,
    pub load: Load,
    pub cop0: Cop0,
    pub gte: Gte,
    /// `r` に入る値の、端数まで求めた位置。
    exact: [Exact; 32],
    cache: Cache,
    /// いまの命令が終わったら、レジスタに入る値。
    arriving: Load,
    /// 掛け算・割り算の結果が出る時刻。
    product_ready: u64,
    /// GTE の計算が終わる時刻。
    gte_ready: u64,
}

impl Default for Cpu {
    fn default() -> Self {
        Self {
            r: [0; 32],
            hi: 0,
            lo: 0,
            pc: RESET,
            branch: Branch::default(),
            load: Load::default(),
            cop0: Cop0::default(),
            gte: Gte::default(),
            exact: [Exact::default(); 32],
            cache: Cache::default(),
            arriving: Load::default(),
            product_ready: 0,
            gte_ready: 0,
        }
    }
}

impl Cpu {
    /// 1命令か、割り込みの受け付け1回を進める。
    pub fn step<B: Bus>(&mut self, bus: &mut B) {
        bus.idle(1);
        let address = self.pc;
        let slot = std::mem::take(&mut self.branch);
        self.arriving = std::mem::take(&mut self.load);
        self.cop0.set_interrupt(bus.has_interrupt());

        let mut opcode = 0;
        let result = if self.cop0.accepts_interrupt() {
            self.finish_gte_command(bus, address);
            Err(Exception::Interrupt)
        } else {
            self.pc = if slot.is_taken {
                slot.target
            } else {
                address.wrapping_add(4)
            };
            self.fetch(bus, address).and_then(|fetched| {
                opcode = fetched;
                self.execute(bus, opcode)
            })
        };
        let Load { register, value } = self.arriving;
        self.set(register, value);
        if let Err(exception) = result {
            self.branch = Branch::default();
            self.load = Load::default();
            self.pc = self.cop0.enter(exception, address, slot, opcode);
        }
    }

    /// 割り込みを受け付けるところにある GTE の計算は、実行してしまう。
    /// 戻る番地は計算のままなので、割り込みの処理が、もう一度実行しないように飛ばす。
    fn finish_gte_command<B: Bus>(&mut self, bus: &mut B, address: u32) {
        if let Ok(opcode) = self.fetch(bus, address)
            && gte::is_command(opcode)
        {
            // 使えないときは、割り込みを優先する。
            let _ = self.execute(bus, opcode);
        }
    }

    fn set(&mut self, register: usize, value: u32) {
        self.r[register] = value;
        self.r[0] = 0;
    }

    /// 命令の結果を入れる。同じレジスタに入るはずだった、前に読んだ値は捨てる。
    fn write_back(&mut self, register: usize, value: u32) {
        self.drop_arriving(register);
        self.set(register, value);
    }

    /// 読んだ値を、次の命令のあとで入れる。
    fn write_later(&mut self, register: usize, value: u32) {
        self.drop_arriving(register);
        if register != 0 {
            self.load = Load { register, value };
        }
    }

    fn drop_arriving(&mut self, register: usize) {
        if self.arriving.register == register {
            self.arriving = Load::default();
        }
    }

    fn fetch<B: Bus>(&mut self, bus: &mut B, address: u32) -> Result<u32, Exception> {
        if !address.is_multiple_of(4) || !self.cop0.can_use(address) {
            return Err(Exception::LoadAddress(address));
        }
        self.cache
            .fetch(bus, address)
            .map_err(|_| Exception::FetchBus)
    }

    fn read<B: Bus>(&mut self, bus: &mut B, address: u32, size: Size) -> Result<u32, Exception> {
        if !size.is_aligned(address) || !self.cop0.can_use(address) {
            return Err(Exception::LoadAddress(address));
        }
        if self.cop0.is_cache_isolated() {
            return Ok(self.cache.read(address) >> (8 * (address & 3)));
        }
        if address == CACHE_CONTROL {
            return Ok(self.cache.control);
        }
        bus.read(address, size).map_err(|_| Exception::DataBus)
    }

    fn write<B: Bus>(
        &mut self,
        bus: &mut B,
        address: u32,
        size: Size,
        value: u32,
    ) -> Result<(), Exception> {
        if !size.is_aligned(address) || !self.cop0.can_use(address) {
            return Err(Exception::StoreAddress(address));
        }
        if self.cop0.is_cache_isolated() {
            self.cache.write(address, value);
            return Ok(());
        }
        if address == CACHE_CONTROL {
            self.cache.control = value;
            return Ok(());
        }
        bus.write(address, size, value)
            .map_err(|_| Exception::DataBus)
    }
}

#[cfg(test)]
mod tests;
