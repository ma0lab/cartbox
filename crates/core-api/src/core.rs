use crate::{Audio, Detail, Frame, Input, SaveError, SaveInfo, StateError};

/// 動作中のゲーム機。画面とは別のスレッドで進める。
pub trait Core: Send {
    /// 電源を入れ直す。カセット・ディスクとセーブは残す。
    fn reset(&mut self);

    /// 1フレーム進める。映像と音は、次に呼ぶまで [`Core::frame`] と [`Core::audio`] で読める。
    fn run_frame(&mut self, input: &Input);

    /// 1秒あたりのフレーム数。
    fn frame_rate(&self) -> f64;

    /// 画面の映像。大きさは途中で変わることがある。
    fn frame(&self) -> Frame<'_>;

    /// 3D を細かく描いた映像を、どれだけの細かさで作るかを決める。初めは作らない。
    /// ゲームの動きと、ほかの出力は変わらない。作れない機種では、何も起きない。
    fn set_detail(&mut self, _detail: Detail) {}

    /// 3D を細かく描いた映像。作っていなければ、[`Core::frame`] と同じ。
    fn fine_frame(&self) -> Frame<'_> {
        self.frame()
    }

    /// 直前の1フレームで出た音。鳴っていない間も、フレームと同じ長さの無音を返す。
    fn audio(&self) -> Audio<'_>;

    /// 不具合を調べるときのための、いまの状態。人が読む文字で、1行ずつ返す。
    fn status(&self) -> Vec<String> {
        Vec::new()
    }

    /// 本体の傾きで操作するゲームか。
    fn has_tilt_sensor(&self) -> bool {
        false
    }

    /// ゲーム本来のセーブの一覧。セーブの無いゲームは空。
    fn saves(&self) -> Vec<SaveInfo> {
        Vec::new()
    }

    /// セーブの中身。ほかのエミュレーターや実機でも使える標準の形式で返す。
    fn save(&self, _id: &str) -> Option<&[u8]> {
        None
    }

    /// 保存しておいたセーブを入れる。ゲームを読み込んだあと、最初の [`Core::run_frame`] の前に呼ぶ。
    ///
    /// [`Core::save`] が返す形のほかに、時計の付いていないものなど、広く使われている形も受け付ける。
    /// 失敗したときは、呼ぶ前の状態を保つ。
    fn load_save(&mut self, _id: &str, _data: &[u8]) -> Result<(), SaveError> {
        Err(SaveError::UnknownId)
    }

    /// どこでもセーブ。コアの版が変わると読めなくなることがある。未対応の機種は `None` を返す。
    fn save_state(&self) -> Option<Vec<u8>> {
        None
    }

    /// 失敗したときは、呼ぶ前の状態を保つ。
    fn load_state(&mut self, _data: &[u8]) -> Result<(), StateError> {
        Err(StateError::Unsupported)
    }

    /// ディスクを入れ替える。`None` はふたを開けた状態。
    /// ディスクの無い機種と、無い番号のときは `false` を返し、何も変えない。
    fn insert_disc(&mut self, _index: Option<usize>) -> bool {
        false
    }
}
