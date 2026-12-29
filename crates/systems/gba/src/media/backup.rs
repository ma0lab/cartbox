//! カセットのセーブ。電源を切っても残るメモリ。

use cartbox_core_api::{CARTRIDGE_SAVE, SaveError, SaveInfo};

use super::eeprom::{self, Eeprom};
use super::flash::Flash;
use super::marks;

const SRAM_SIZE: usize = 0x8000;
/// SRAM を、後ろに余りを付けて残すエミュレーターのセーブの大きさ。
const PADDED_SRAM_SIZE: usize = 0x1_0000;

/// セーブに使われている部品。
#[derive(Default)]
enum Chip {
    #[default]
    None,
    Sram,
    Flash(Flash),
    Eeprom(Eeprom),
}

impl Chip {
    /// ROM に入っている印で見分ける。
    fn find(rom: &[u8]) -> Self {
        let chip = |mark: &[u8]| {
            // ほとんどの場所は、最初の1文字で外れる。
            if !matches!(mark[0], b'S' | b'F' | b'E') {
                None
            } else if mark.starts_with(b"SRAM_V") || mark.starts_with(b"SRAM_F_V") {
                Some(Self::Sram)
            } else if mark.starts_with(b"FLASH_V") || mark.starts_with(b"FLASH512_V") {
                Some(Self::Flash(Flash::new(1)))
            } else if mark.starts_with(b"FLASH1M_V") {
                Some(Self::Flash(Flash::new(2)))
            } else if mark.starts_with(b"EEPROM_V") {
                Some(Self::Eeprom(Eeprom::default()))
            } else {
                None
            }
        };
        marks(rom).find_map(chip).unwrap_or_default()
    }

    /// 分かっている中で、一番小さい大きさ。
    fn size(&self) -> usize {
        match self {
            Self::None => 0,
            Self::Sram => SRAM_SIZE,
            Self::Flash(flash) => flash.size(),
            // 2つの大きさがあり、ゲームが使うまで分からない。
            Self::Eeprom(_) => eeprom::SMALL_SIZE,
        }
    }

    /// `size` バイトのセーブのうち、使う大きさ。読み込めない大きさなら `None`。
    fn accepted_size(&self, size: usize) -> Option<usize> {
        match (self, size) {
            (Self::Sram, PADDED_SRAM_SIZE) => Some(SRAM_SIZE),
            (Self::Eeprom(_), eeprom::LARGE_SIZE) => Some(size),
            _ => (size == self.size()).then_some(size),
        }
    }
}

#[derive(Default)]
pub struct Backup {
    chip: Chip,
    /// 部品の中身。後ろに、保存用の形にした時計が続くことがある。
    memory: Vec<u8>,
    /// `memory` のうち、部品の中身の大きさ。
    size: usize,
    revision: u64,
}

impl Backup {
    pub fn new(rom: &[u8]) -> Self {
        let chip = Chip::find(rom);
        Self {
            memory: vec![0xFF; chip.size()],
            size: chip.size(),
            chip,
            revision: 0,
        }
    }

    /// 部品への命令の途中なら、やめる。
    pub fn reset(&mut self) {
        match &mut self.chip {
            Chip::Flash(flash) => *flash = Flash::new(flash.banks()),
            Chip::Eeprom(eeprom) => *eeprom = Eeprom::default(),
            Chip::None | Chip::Sram => {}
        }
    }

    /// 0E00_0000 からの番地を読む。
    pub fn read(&self, address: u32) -> u8 {
        let memory = &self.memory[..self.size];
        match &self.chip {
            Chip::Sram => memory[address as usize % SRAM_SIZE],
            Chip::Flash(flash) => flash.read(memory, address),
            Chip::None | Chip::Eeprom(_) => 0xFF,
        }
    }

    pub fn write(&mut self, address: u32, value: u8) {
        let memory = &mut self.memory[..self.size];
        let has_changed = match &mut self.chip {
            Chip::Sram => {
                let cell = &mut memory[address as usize % SRAM_SIZE];
                std::mem::replace(cell, value) != value
            }
            Chip::Flash(flash) => flash.write(memory, address, value),
            Chip::None | Chip::Eeprom(_) => false,
        };
        if has_changed {
            self.mark_changed();
        }
    }

    /// EEPROM から1ビット読む。EEPROM が無ければ `None`。
    pub fn read_bit(&mut self) -> Option<bool> {
        let Chip::Eeprom(eeprom) = &mut self.chip else {
            return None;
        };
        if let Some(command) = eeprom.take_command() {
            if command.size > self.size {
                let trailer = self.memory.split_off(self.size);
                self.size = command.size;
                self.memory.resize(self.size, 0xFF);
                self.memory.extend(trailer);
            }
            if eeprom.run(&command, &mut self.memory[..self.size]) {
                self.revision += 1;
            }
        }
        Some(eeprom.read())
    }

    pub fn write_bit(&mut self, bit: bool) {
        if let Chip::Eeprom(eeprom) = &mut self.chip {
            eeprom.write(bit);
        }
    }

    /// 部品の中身の後ろに付けるものを、入れ替える。
    pub fn set_trailer(&mut self, trailer: &[u8]) {
        self.memory.truncate(self.size);
        self.memory.extend(trailer);
    }

    /// ゲームがセーブの中身を変えた。
    pub fn mark_changed(&mut self) {
        self.revision += 1;
    }

    pub fn save_info(&self) -> Option<SaveInfo> {
        (!self.memory.is_empty()).then_some(SaveInfo {
            id: CARTRIDGE_SAVE,
            size: self.memory.len(),
            revision: self.revision,
        })
    }

    pub fn save(&self, id: &str) -> Option<&[u8]> {
        self.save_info()
            .filter(|info| info.id == id)
            .map(|_| &self.memory[..])
    }

    /// 部品の中身を入れる。大きさが合わなければ、何も変えずに `false` を返す。
    pub fn load(&mut self, id: &str, data: &[u8]) -> Result<bool, SaveError> {
        self.save(id).ok_or(SaveError::UnknownId)?;
        let Some(size) = self.chip.accepted_size(data.len()) else {
            return Ok(false);
        };
        let trailer = self.memory.split_off(self.size);
        self.size = size;
        self.memory = data[..size].to_vec();
        self.memory.extend(trailer);
        Ok(true)
    }
}
