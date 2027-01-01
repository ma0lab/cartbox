//! GTE の計算。

use super::divide::divide;
use super::exact::Exact;
use super::{Gte, Matrix, Vector};

/// 平行移動・背景の色・遠くの色の番号。
const TRANSLATION: usize = 0;
const BACKGROUND: usize = 1;
const FAR_COLOR: usize = 2;
/// 行列の番号。
const ROTATION: usize = 0;
const LIGHT: usize = 1;
const LIGHT_COLOR: usize = 2;

/// 命令で選べる、結果の扱い。
#[derive(Clone, Copy)]
struct Options {
    /// 結果を右にずらすビット数。0か12。
    shift: u32,
    /// IR1〜IR3 の下限を0にする。
    is_positive: bool,
}

/// 色の計算の、最後にすること。
#[derive(Clone, Copy, PartialEq, Eq)]
enum Finish {
    /// 光の色のまま。
    Light,
    /// 元の色を掛ける。
    Color,
    /// 元の色を掛け、遠くの色を混ぜる。
    Depth,
}

impl Gte {
    pub fn execute(&mut self, opcode: u32) {
        let options = Options {
            shift: if opcode & 1 << 19 != 0 { 12 } else { 0 },
            is_positive: opcode & 1 << 10 != 0,
        };
        self.flags = 0;
        match opcode & 0x3F {
            0x01 => self.project(&[0], options),
            0x06 => self.find_side(),
            0x0C => self.cross(options),
            0x10 => {
                let color = self.color;
                self.fade(widen(color), options);
            }
            0x11 => {
                let base = self.vector_ir().map(|ir| i64::from(ir) << 12);
                self.fade(base, options);
            }
            0x12 => self.multiply(opcode, options),
            0x13 => self.light(&[0], Finish::Depth, options),
            0x14 => self.color_light(Finish::Depth, options),
            0x16 => self.light(&[0, 1, 2], Finish::Depth, options),
            0x1B => self.light(&[0], Finish::Color, options),
            0x1C => self.color_light(Finish::Color, options),
            0x1E => self.light(&[0], Finish::Light, options),
            0x20 => self.light(&[0, 1, 2], Finish::Light, options),
            0x28 => {
                let squares = self.vector_ir().map(|ir| i64::from(ir) * i64::from(ir));
                self.set_vector(squares, options);
            }
            0x29 => {
                let base = self.tinted();
                self.fade(base, options);
            }
            0x2A => {
                for _ in 0..3 {
                    // 色を1つ足すたびに、次の色が先頭に来る。
                    let color = self.colors[0];
                    self.fade(widen(color), options);
                }
            }
            0x2D => self.average(&[1, 2, 3], 0),
            0x2E => self.average(&[0, 1, 2, 3], 1),
            0x30 => self.project(&[0, 1, 2], options),
            0x3D => self.interpolate([0; 3], options),
            0x3E => {
                let base = [1, 2, 3].map(|index| i64::from(self.mac[index]) << options.shift);
                self.interpolate(base, options);
            }
            0x3F => self.light(&[0, 1, 2], Finish::Color, options),
            _ => {}
        }
        self.summarize_flags();
    }

    fn vector_ir(&self) -> Vector<i16> {
        [self.ir[1], self.ir[2], self.ir[3]]
    }

    /// あふれたら印を残し、44ビットに切り詰める。`axis` は0〜2。
    fn wrap(&mut self, axis: usize, value: i64) -> i64 {
        const LIMIT: i64 = 1 << 43;
        if value >= LIMIT {
            self.flags |= 1 << (30 - axis);
        } else if value < -LIMIT {
            self.flags |= 1 << (27 - axis);
        }
        value << 20 >> 20
    }

    /// 32ビットに入らなければ、印を残す。
    fn set_mac0(&mut self, value: i64) -> i64 {
        if value > i32::MAX.into() {
            self.flags |= 1 << 16;
        } else if value < i32::MIN.into() {
            self.flags |= 1 << 15;
        }
        self.mac[0] = value as i32;
        value
    }

    /// `value` を範囲に収める。はみ出したら、`flag` のビットに印を残す。
    fn limit(&mut self, value: i64, min: i64, max: i64, flag: u32) -> i64 {
        let limited = value.clamp(min, max);
        if limited != value {
            self.flags |= 1 << flag;
        }
        limited
    }

    fn set_ir(&mut self, axis: usize, value: i32, is_positive: bool) {
        let min = if is_positive { 0 } else { -0x8000 };
        self.ir[axis + 1] = self.limit(value.into(), min, 0x7FFF, 24 - axis as u32) as i16;
    }

    fn set_axis(&mut self, axis: usize, value: i64, options: Options) {
        let value = self.wrap(axis, value);
        self.mac[axis + 1] = (value >> options.shift) as i32;
        self.set_ir(axis, self.mac[axis + 1], options.is_positive);
    }

    fn set_vector(&mut self, values: Vector<i64>, options: Options) {
        for (axis, value) in values.into_iter().enumerate() {
            self.set_axis(axis, value, options);
        }
    }

    /// 平行移動に、行列の1行と `vector` の積を、順に足す。
    fn sum(&mut self, axis: usize, start: i32, row: Vector<i16>, vector: Vector<i16>) -> i64 {
        let mut sum = i64::from(start) << 12;
        for (a, b) in row.into_iter().zip(vector) {
            sum = self.wrap(axis, sum + i64::from(a) * i64::from(b));
        }
        sum
    }

    fn transform(
        &mut self,
        matrix: &Matrix,
        vector: Vector<i16>,
        translation: Vector<i32>,
        options: Options,
    ) {
        for (axis, row) in matrix.iter().enumerate() {
            let sum = self.sum(axis, translation[axis], *row, vector);
            self.set_axis(axis, sum, options);
        }
    }

    /// 頂点を、画面での位置と奥行きに直す（RTPS・RTPT）。
    fn project(&mut self, vectors: &[usize], options: Options) {
        let mut scale = 0;
        for index in vectors {
            let vector = self.vectors[*index];
            let (matrix, translation) = (self.matrices[ROTATION], self.translations[TRANSLATION]);
            let sums = [0, 1].map(|axis| {
                let sum = self.sum(axis, translation[axis], matrix[axis], vector);
                self.set_axis(axis, sum, options);
                sum
            });
            let sum = self.sum(2, translation[2], matrix[2], vector);
            let sums = [sums[0], sums[1], sum];
            self.mac[3] = (sum >> options.shift) as i32;
            let depth = (sum >> 12) as i32;
            // IR3 の印は、設定に関係なく、ずらした値と、負も許す範囲で決まる。
            let flags = self.flags;
            self.set_ir(2, self.mac[3], options.is_positive);
            self.flags = flags;
            self.limit(depth.into(), -0x8000, 0x7FFF, 22);

            let depth = self.limit(depth.into(), 0, 0xFFFF, 18) as u16;
            self.depths = [self.depths[1], self.depths[2], self.depths[3], depth];
            let quotient = divide(self.distance, depth);
            if quotient.is_none() {
                self.flags |= 1 << 17;
            }
            scale = quotient.map_or(0x1FFFF, i64::from);
            let point = [0, 1].map(|axis| {
                let offset = i64::from(self.center[axis]);
                let position = self.set_mac0(scale * i64::from(self.ir[axis + 1]) + offset);
                self.limit(position >> 16, -0x400, 0x3FF, 14 - axis as u32) as i16
            });
            self.push_point(point);
            self.exact_points[2] = Exact::new(sums, self.distance, self.center, point);
        }
        let offset = i64::from(self.depth_offset);
        let ratio = self.set_mac0(scale * i64::from(self.depth_scale) + offset);
        self.ir[0] = self.limit(ratio >> 12, 0, 0x1000, 12) as i16;
    }

    /// 3点が時計回りか、反時計回りか（NCLIP）。
    fn find_side(&mut self) {
        let [a, b, c] = self.points.map(|point| point.map(i64::from));
        let product = |p: [i64; 2], q: [i64; 2]| p[0] * q[1] - p[1] * q[0];
        self.set_mac0(product(a, b) + product(b, c) + product(c, a));
    }

    /// 外積（OP）。片方は、回転の行列の対角線に入っている。
    fn cross(&mut self, options: Options) {
        let ir = self.vector_ir().map(i64::from);
        let matrix = &self.matrices[ROTATION];
        let other = [0, 1, 2].map(|index| i64::from(matrix[index][index]));
        let values = [(1, 2), (2, 0), (0, 1)].map(|(a, b)| ir[b] * other[a] - ir[a] * other[b]);
        self.set_vector(values, options);
    }

    /// 奥行きの平均（AVSZ3・AVSZ4）。
    fn average(&mut self, depths: &[usize], scale: usize) {
        let sum: i64 = depths
            .iter()
            .map(|index| i64::from(self.depths[*index]))
            .sum();
        let average = self.set_mac0(sum * i64::from(self.average_scales[scale]));
        self.average_depth = self.limit(average >> 12, 0, 0xFFFF, 18) as u16;
    }

    /// 行列・ベクトル・平行移動を選んで掛ける（MVMVA）。
    fn multiply(&mut self, opcode: u32, options: Options) {
        let matrix = match opcode >> 17 & 3 {
            3 => self.garbage_matrix(),
            index => self.matrices[index as usize],
        };
        let vector = match opcode >> 15 & 3 {
            3 => self.vector_ir(),
            index => self.vectors[index as usize],
        };
        match opcode >> 13 & 3 {
            3 => self.transform(&matrix, vector, [0; 3], options),
            2 => self.multiply_with_far_color(&matrix, vector, options),
            index => {
                let translation = self.translations[index as usize];
                self.transform(&matrix, vector, translation, options);
            }
        }
    }

    /// 無い行列を選んだときに使われる値。
    fn garbage_matrix(&self) -> Matrix {
        let red = i16::from(self.color[0]) << 4;
        let rotation = &self.matrices[ROTATION];
        [
            [-red, red, self.ir[0]],
            [rotation[0][2]; 3],
            [rotation[1][1]; 3],
        ]
    }

    /// 遠くの色を足す設定では、実機の間違いで、最初の項までが、印だけを残して消える。
    fn multiply_with_far_color(&mut self, matrix: &Matrix, vector: Vector<i16>, options: Options) {
        let vector = vector.map(i64::from);
        for (axis, row) in matrix.iter().enumerate() {
            let row = row.map(i64::from);
            let far = i64::from(self.translations[FAR_COLOR][axis]) << 12;
            let lost = self.wrap(axis, far + row[0] * vector[0]);
            self.set_ir(axis, (lost >> options.shift) as i32, false);
            let sum = self.wrap(axis, row[1] * vector[1]);
            self.set_axis(axis, sum + row[2] * vector[2], options);
        }
    }

    /// 面の向きから、光の当たった色を求める（NCS・NCCS・NCDS と、3つ続ける版）。
    fn light(&mut self, vectors: &[usize], finish: Finish, options: Options) {
        for index in vectors {
            let (matrix, vector) = (self.matrices[LIGHT], self.vectors[*index]);
            self.transform(&matrix, vector, [0; 3], options);
            self.color_light(finish, options);
        }
    }

    /// 光の強さ（IR1〜IR3）から、色を求める（CC・CDP）。
    fn color_light(&mut self, finish: Finish, options: Options) {
        let (matrix, background) = (self.matrices[LIGHT_COLOR], self.translations[BACKGROUND]);
        let light = self.vector_ir();
        self.transform(&matrix, light, background, options);
        match finish {
            Finish::Light => self.push_color(),
            Finish::Color => {
                let color = self.tinted();
                self.set_vector(color, options);
                self.push_color();
            }
            Finish::Depth => {
                let color = self.tinted();
                self.fade(color, options);
            }
        }
    }

    /// 元の色に、IR1〜IR3 を掛けたもの。
    fn tinted(&self) -> Vector<i64> {
        let ir = self.vector_ir();
        [0, 1, 2].map(|axis| (i64::from(self.color[axis]) * i64::from(ir[axis])) << 4)
    }

    /// `base` に、IR0 の割合で、遠くの色を混ぜる。
    fn fade(&mut self, base: Vector<i64>, options: Options) {
        let far = self.translations[FAR_COLOR];
        let difference = [0, 1, 2].map(|axis| (i64::from(far[axis]) << 12) - base[axis]);
        // 差には、負の値も許す。
        let signed = Options {
            is_positive: false,
            ..options
        };
        self.set_vector(difference, signed);
        self.interpolate(base, options);
    }

    /// `base` に、IR0 と IR1〜IR3 の積を足す（GPF・GPL）。
    fn interpolate(&mut self, base: Vector<i64>, options: Options) {
        let (ratio, ir) = (i64::from(self.ir[0]), self.vector_ir());
        let values = [0, 1, 2].map(|axis| base[axis] + ratio * i64::from(ir[axis]));
        self.set_vector(values, options);
        self.push_color();
    }

    /// MAC1〜MAC3 を、色として残す。
    fn push_color(&mut self) {
        let [red, green, blue] = [0, 1, 2].map(|axis| {
            let value = self.mac[axis + 1] >> 4;
            self.limit(value.into(), 0, 0xFF, 21 - axis as u32) as u8
        });
        let color = [red, green, blue, self.color[3]];
        self.colors = [self.colors[1], self.colors[2], color];
    }
}

fn widen([red, green, blue, _]: [u8; 4]) -> Vector<i64> {
    [red, green, blue].map(|channel| i64::from(channel) << 16)
}
