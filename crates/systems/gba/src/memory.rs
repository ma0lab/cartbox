//! メモリの中身の読み書き。バスと画面で共用する。

/// `offset` を大きさにそろえて、`size` バイト読む。
pub fn load(memory: &[u8], offset: usize, size: u32) -> u32 {
    let offset = offset & !(size as usize - 1);
    match size {
        4 => u32::from_le_bytes(memory[offset..offset + 4].try_into().unwrap()),
        2 => u16::from_le_bytes([memory[offset], memory[offset + 1]]).into(),
        _ => memory[offset].into(),
    }
}

pub fn store(memory: &mut [u8], offset: usize, size: u32, value: u32) {
    let offset = offset & !(size as usize - 1);
    match size {
        4 => memory[offset..offset + 4].copy_from_slice(&value.to_le_bytes()),
        2 => memory[offset..offset + 2].copy_from_slice(&(value as u16).to_le_bytes()),
        _ => memory[offset] = value as u8,
    }
}

/// 32ビットの値から、`address` の位置の `size` バイトを取り出す。
pub fn extract(word: u32, address: u32, size: u32) -> u32 {
    match size {
        4 => word,
        2 => word >> (8 * (address & 2)) & 0xFFFF,
        _ => word >> (8 * (address & 3)) & 0xFF,
    }
}

/// 32ビットの値の中での、`address` の位置の `size` バイトの場所。`(ずらすビット数, マスク)`。
pub fn lane(address: u32, size: u32) -> (u32, u32) {
    let shift = 8 * (address & 3 & !(size - 1));
    (shift, u32::MAX >> (32 - 8 * size) << shift)
}
