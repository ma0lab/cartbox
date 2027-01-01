//! 遊んでいる途中のメニュー。ゲームを止めて、下からゲーム機の本体を出す。

use std::time::{Duration, Instant};

use cartbox_core_api::{Button, Buttons};
use cartbox_text::text;
use eframe::egui::emath::ease_in_ease_out;
use eframe::egui::{
    self, Color32, Context, FontId, Painter, Pos2, Rect, Response, Sense, Shadow, Stroke, Ui, Vec2,
    pos2, vec2,
};

use crate::casing;
use crate::colors::{HIGHLIGHT, INK, TEXT};
use crate::console::{self, BUTTON_INK, Console, push_button};
use crate::icons::Icon;
use crate::looks::COLORS;
use crate::screens::{Scene, Screens};
use crate::shelf::Cartridge;
use crate::swap::{DiscTag, Touch};
use crate::widgets::is_pointed;

/// 本体が出てくる時間と、引っ込む時間。
const OPEN: Duration = Duration::from_millis(370);
const CLOSE: Duration = Duration::from_millis(300);
/// 電源を切ってから暗くなり始めるまでの時間と、暗くなりきるまでの時間。
const UNLIT: Duration = Duration::from_millis(230);
const FADE: Duration = Duration::from_millis(400);

/// 差さったカセットが、本体の上に出る分の高さ。
const CARTRIDGE: f32 = 14.0;
/// 隠れている間、カセットも画面の外に出るように、本体を下げる長さ。
const HIDDEN: f32 = console::HEIGHT + 30.0;
const RESUME_RADIUS: f32 = 36.0;
/// 選んだボタンを囲む輪の半径と、ボタンのまん中から名前までの高さ。
const RING: f32 = 23.0;
const NAME_ABOVE: f32 = 46.0;
/// 名前と、ウィンドウの端との間。
pub const NAME_MARGIN: f32 = 14.0;

/// 名前の札の高さ。
const NAME_HEIGHT: f32 = 28.0;

/// メニューで選べるもの。左から並んでいる順。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Item {
    Power,
    /// 差さっているディスク。組のときだけ選べる。
    Disc,
    Resume,
    Settings,
}

const ITEMS: [Item; 4] = [Item::Power, Item::Disc, Item::Resume, Item::Settings];
/// 本体の右側のボタンの数。
pub const BUTTONS: usize = 1;

impl Item {
    fn name(self) -> &'static str {
        match self {
            Self::Power => text!("menu.shelf"),
            Self::Disc => text!("menu.disc"),
            Self::Resume => text!("menu.resume"),
            Self::Settings => text!("common.settings"),
        }
    }
}

/// ゲームの画面の出し方。
#[derive(Clone, Copy)]
pub struct Look {
    /// 本体の色。[`COLORS`] の番号。
    pub casing: usize,
    /// 画面だけを出す。
    pub is_bare: bool,
}

/// メニューでしたこと。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    /// 閉じ終わった。
    Closed,
    /// 電源ボタンが押された。やめてよければ、[`Menu::turn_off`] を呼ぶ。
    PressPower,
    /// 電源を切って、暗くなりきった。
    TurnedOff,
    /// 設定の画面を開く。
    Settings,
    /// この番号のディスクに入れ替えた。
    InsertDisc(usize),
}

/// 値は、それぞれが始まった時刻。
#[derive(Debug, Clone, Copy)]
enum State {
    /// 開いている途中か、開いている。
    Open(Instant),
    Closing(Instant),
    /// 電源を切った。開いている途中なら、開ききるまで動かし続ける。
    Off {
        opened_at: Instant,
        at: Instant,
    },
}

pub struct Menu {
    /// 本体に差さっているカセット。
    cartridge: Option<Cartridge>,
    discs: DiscTag,
    picked: Item,
    state: State,
}

impl Menu {
    pub fn new(cartridge: Option<Cartridge>) -> Self {
        Self {
            discs: DiscTag::default(),
            cartridge,
            picked: Item::Resume,
            state: State::Open(Instant::now()),
        }
    }

    /// 差さっているカセットを、新しいラベルのものに替える。
    pub fn set_cartridge(&mut self, cartridge: Option<Cartridge>) {
        if let Some(cartridge) = &cartridge {
            self.discs.point(cartridge.files().inserted());
        }
        self.cartridge = cartridge;
    }

    /// 操作を受け付けるか。閉じる途中・電源を切ったあと・ディスクを入れ替える間は、受け付けない。
    pub fn is_open(&self) -> bool {
        matches!(self.state, State::Open(_)) && !self.discs.is_moving()
    }

    /// いま選べるもの。左から並んでいる順。
    fn items(&self) -> Vec<Item> {
        let has_discs = self.cartridge.as_ref().is_some_and(DiscTag::is_needed);
        let items = ITEMS.into_iter();
        items
            .filter(|item| *item != Item::Disc || has_discs)
            .collect()
    }

    /// 閉じ始める。開いている途中なら、そこから引き返す。
    pub fn close(&mut self) {
        if self.is_open() {
            let rest = CLOSE.mul_f32(1.0 - self.progress());
            self.state = State::Closing(Instant::now() - rest);
        }
    }

    /// 電源を切る。
    pub fn turn_off(&mut self) {
        if let State::Open(opened_at) = self.state {
            let at = Instant::now();
            self.state = State::Off { opened_at, at };
        }
    }

    /// 本体が出てきた割合。
    fn progress(&self) -> f32 {
        match self.state {
            State::Open(opened_at) | State::Off { opened_at, .. } => {
                opened_at.elapsed().div_duration_f32(OPEN).min(1.0)
            }
            State::Closing(at) => 1.0 - at.elapsed().div_duration_f32(CLOSE).min(1.0),
        }
    }

    /// 画面の暗さ。1 で真っ暗。
    fn darkness(&self) -> f32 {
        let State::Off { at, .. } = self.state else {
            return 0.0;
        };
        let faded = at.elapsed().saturating_sub(UNLIT);
        faded.div_duration_f32(FADE).min(1.0)
    }

    /// メニューを出し、したことを返す。`pressed` は、新しく押されたボタン。
    /// `below` は、遊んでいる間に、画面の下で使っている高さ。
    pub fn show(
        &mut self,
        context: &Context,
        pressed: Buttons,
        screens: &mut Screens,
        look: Look,
        below: f32,
    ) -> Option<Change> {
        let mut change = self.press(pressed);
        if let Some(index) = self.discs.finish()
            && let Some(cartridge) = &mut self.cartridge
        {
            // 入れ替えたら、そのままゲームに戻る。
            cartridge.insert_disc(index);
            self.close();
            change = Some(Change::InsertDisc(index));
        }
        let progress = self.progress();
        let darkness = self.darkness();
        egui::CentralPanel::default()
            .frame(egui::Frame::new())
            .show(context, |ui| {
                let clicked = self.draw(ui, screens, look, below, (progress, darkness));
                change = change.or(clicked);
            });
        if !self.is_open() || progress < 1.0 {
            context.request_repaint();
        }
        // 最後の1コマを描いてから知らせる。
        match self.state {
            State::Open(_) => change,
            State::Closing(_) => change.or((progress <= 0.0).then_some(Change::Closed)),
            State::Off { .. } => (darkness >= 1.0).then_some(Change::TurnedOff),
        }
    }

    fn press(&mut self, pressed: Buttons) -> Option<Change> {
        if !self.is_open() {
            return None;
        }
        let items = self.items();
        let place = items.iter().position(|item| *item == self.picked)?;
        if pressed.is_pressed(Button::Left) {
            self.pick(items[place.saturating_sub(1)]);
        }
        if pressed.is_pressed(Button::Right) {
            self.pick(items[(place + 1).min(items.len() - 1)]);
        }
        let is_up = pressed.is_pressed(Button::Up);
        let is_down = pressed.is_pressed(Button::Down);
        if self.picked == Item::Disc && (is_up || is_down) {
            self.discs.step(self.cartridge.as_ref()?, is_down);
        }
        if pressed.is_pressed(Button::South) {
            self.close();
        } else if pressed.is_pressed(Button::East) || pressed.is_pressed(Button::Start) {
            return self.choose(self.picked);
        }
        None
    }

    /// ディスクを選んだときは、いま入っているものから選び始める。
    fn pick(&mut self, item: Item) {
        if item == Item::Disc
            && self.picked != item
            && let Some(cartridge) = &self.cartridge
        {
            self.discs.point(cartridge.files().inserted());
        }
        self.picked = item;
    }

    fn choose(&mut self, item: Item) -> Option<Change> {
        self.picked = item;
        match item {
            Item::Disc => {
                self.discs.start(self.cartridge.as_ref()?);
                None
            }
            Item::Power => Some(Change::PressPower),
            Item::Resume => {
                self.close();
                None
            }
            Item::Settings => Some(Change::Settings),
        }
    }

    /// マウスを動かして乗せたら選び、押したら、その働きをする。
    fn point(&mut self, response: &Response, item: Item) -> Option<Change> {
        if !self.is_open() {
            return None;
        }
        if is_pointed(response) {
            self.picked = item;
        }
        response.clicked().then(|| self.choose(item)).flatten()
    }

    fn draw(
        &mut self,
        ui: &Ui,
        screens: &mut Screens,
        look: Look,
        below: f32,
        (progress, darkness): (f32, f32),
    ) -> Option<Change> {
        let area = ui.max_rect();
        let painter = ui.painter();
        let amount = ease_in_ease_out(progress);
        let is_off = matches!(self.state, State::Off { .. });

        // 画面だけのときは、大きさを変えず、本体を上に重ねる。
        let above_console = area.with_max_y(area.bottom() - console::HEIGHT - CARTRIDGE);
        let paused = if look.is_bare { area } else { above_console };
        let color = casing::faded(ui.ctx(), COLORS[look.casing].body);
        let scene = Scene {
            area,
            playing: area.with_max_y(area.bottom() - below),
            paused: (paused, amount),
            casing: (!look.is_bare).then_some(color),
            engraving: 1.0,
            is_on: !is_off,
            scale: 1.0,
        };
        let screen = screens.draw(painter, &scene).screen;
        let floor = area.with_min_y(area.bottom() - console::HEIGHT);
        let floor = floor.translate(vec2(0.0, HIDDEN * (1.0 - amount)));
        let console = Console::new(floor, BUTTONS);
        let mut touched = screen;
        let has_disc_tag = self.picked == Item::Disc && !is_off;
        if has_disc_tag {
            // ディスクから札へマウスを動かす間に、「つづける」に変わらないようにする。
            touched.max.y = touched.max.y.min(DiscTag::top(console.hole()));
        }
        // 画面が本体の後ろまで広がるときは、札より上だけで受け付ける。
        if look.is_bare {
            let tags = console.button(0).y - NAME_ABOVE - NAME_HEIGHT / 2.0;
            touched = touched.intersect(area.with_max_y(tags));
        }
        let response = ui.interact(touched, ui.id().with("screen"), Sense::CLICK);
        let mut change = self.point(&response, Item::Resume);
        if !is_off {
            draw_resume(
                painter,
                screen.center(),
                self.picked == Item::Resume,
                amount,
            );
        }
        painter.rect_filled(area, 0.0, Color32::BLACK.gamma_multiply(darkness));

        let shadow = Shadow {
            offset: [0, -4],
            blur: 26,
            spread: 0,
            color: Color32::from_black_alpha((150.0 * amount) as u8),
        };
        painter.add(shadow.as_shape(floor.shrink2(vec2(20.0, 10.0)), 24));
        let light = self.cartridge.as_ref().map(Cartridge::light);
        console.draw(ui, light.filter(|_| !is_off));
        if let Some(cartridge) = &self.cartridge {
            if DiscTag::is_needed(cartridge) {
                let is_usable = self.is_open();
                let touch = self
                    .discs
                    .show(ui, cartridge, console.hole(), has_disc_tag, is_usable);
                match touch {
                    Some(Touch::Disc) => self.pick(Item::Disc),
                    Some(Touch::Chosen) => change = change.or(self.choose(Item::Disc)),
                    None => {}
                }
            } else {
                cartridge.draw_inserted(painter, console.hole());
            }
        }
        let mut picked = None;
        for (item, icon, center) in [
            (Item::Settings, Icon::Settings, console.button(0)),
            (Item::Power, Icon::Power, console.power()),
        ] {
            let is_down = is_off && item == Item::Power;
            let response = push_button(ui, center, icon, BUTTON_INK, item.name(), is_down);
            change = change.or(self.point(&response, item));
            if self.picked == item {
                picked = Some(center);
            }
        }
        if let Some(center) = picked
            && !is_off
        {
            painter.circle_stroke(center, RING, Stroke::new(2.5, HIGHLIGHT));
            draw_name(painter, center - vec2(0.0, NAME_ABOVE), self.picked.name());
        }
        change
    }
}

/// 画面のまん中の、つづけるボタン。
fn draw_resume(painter: &Painter, center: Pos2, is_picked: bool, amount: f32) {
    let (back, ink) = if is_picked {
        (HIGHLIGHT, INK)
    } else {
        (Color32::from_black_alpha(130), TEXT)
    };
    painter.circle_filled(center, RESUME_RADIUS, back.gamma_multiply(amount));
    if is_picked {
        let ring = Stroke::new(2.0, HIGHLIGHT.gamma_multiply(0.7 * amount));
        painter.circle_stroke(center, RESUME_RADIUS + 6.0, ring);
    }
    // 三角は、重さのまん中が左に寄って見える。
    let center = center + vec2(1.0, 0.0);
    Icon::Play.draw(painter, center, 14.0, ink.gamma_multiply(amount));
}

/// 幅が `width` の札のまん中を、札が `window` の外へ出ないようにずらす。
pub fn tag_center(window: Rect, center: Pos2, width: f32) -> Pos2 {
    let side = width / 2.0 + NAME_MARGIN;
    let x = center.x.min(window.right() - side);
    pos2(x.max(window.left() + side), center.y)
}

/// ボタンの上に出す、白い札。ウィンドウの外へ出ないようにずらし、その場所を返す。
pub fn draw_tag(painter: &Painter, center: Pos2, size: Vec2) -> Rect {
    let center = tag_center(painter.clip_rect(), center, size.x);
    let tag = Rect::from_center_size(center, size);
    let shadow = Shadow {
        offset: [0, 4],
        blur: 14,
        spread: 0,
        color: Color32::from_black_alpha(120),
    };
    let radius = size.y / 2.0;
    painter.add(shadow.as_shape(tag, radius));
    painter.rect_filled(tag, radius, TEXT);
    tag
}

fn draw_name(painter: &Painter, center: Pos2, name: &str) {
    let text = painter.layout_no_wrap(name.to_owned(), FontId::proportional(13.0), INK);
    let tag = draw_tag(painter, center, vec2(text.size().x + 28.0, NAME_HEIGHT));
    painter.galley(tag.center() - text.size() / 2.0, text, INK);
}

#[cfg(test)]
impl Menu {
    /// `duration` だけ、時間が過ぎたことにする。
    pub fn skip(&mut self, duration: Duration) {
        self.discs.skip(duration);
        match &mut self.state {
            State::Open(at) | State::Closing(at) => *at -= duration,
            State::Off { opened_at, at } => {
                *opened_at -= duration;
                *at -= duration;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{Event, Modifiers, PointerButton, RawInput};

    const LONG: Duration = Duration::from_secs(5);

    /// 開ききったメニュー。
    struct Screen {
        menu: Menu,
        is_bare: bool,
        screens: Screens,
        context: Context,
    }

    impl Screen {
        fn new() -> Self {
            let mut menu = Menu::new(None);
            menu.skip(LONG);
            let context = Context::default();
            let mut screen = Self {
                menu,
                is_bare: false,
                screens: crate::screens::screens(&context, vec2(160.0, 144.0)),
                context,
            };
            screen.update(&[], vec![]);
            screen
        }

        fn update(&mut self, pressed: &[Button], events: Vec<Event>) -> Option<Change> {
            let raw = RawInput {
                screen_rect: Some(window()),
                events,
                ..Default::default()
            };
            let pressed: Buttons = pressed.iter().copied().collect();
            let mut change = None;
            let _ = self.context.run(raw, |context| {
                let look = Look {
                    casing: 0,
                    is_bare: self.is_bare,
                };
                let screens = &mut self.screens;
                change = self.menu.show(context, pressed, screens, look, 0.0);
            });
            change
        }

        fn click(&mut self, at: Pos2) -> Option<Change> {
            let button = |pressed| Event::PointerButton {
                pos: at,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            };
            let events = [Event::PointerMoved(at), button(true), button(false)];
            let changes = events.map(|event| self.update(&[], vec![event]));
            changes.into_iter().flatten().next()
        }
    }

    fn window() -> Rect {
        Rect::from_min_size(Pos2::ZERO, crate::SIZE.into())
    }

    fn console() -> Console {
        let area = window().with_min_y(window().bottom() - console::HEIGHT);
        Console::new(area, BUTTONS)
    }

    #[test]
    fn left_and_right_reach_every_item() {
        let mut screen = Screen::new();
        assert_eq!(screen.menu.picked, Item::Resume);
        assert_eq!(screen.update(&[Button::Left], vec![]), None);
        assert_eq!(
            screen.update(&[Button::East], vec![]),
            Some(Change::PressPower)
        );
        for _ in 0..2 {
            screen.update(&[Button::Right], vec![]);
        }
        let change = screen.update(&[Button::Start], vec![]);
        assert_eq!(change, Some(Change::Settings));
        // 端から先へは動かない。
        screen.update(&[Button::Right], vec![]);
        assert_eq!(screen.menu.picked, Item::Settings);
    }

    #[test]
    fn buttons_work_with_the_mouse() {
        let console = console();
        for (at, expected) in [
            (console.power(), Change::PressPower),
            (console.button(0), Change::Settings),
        ] {
            assert_eq!(Screen::new().click(at), Some(expected));
        }
    }

    #[test]
    fn the_mouse_can_reach_the_tag_over_a_large_screen() {
        let mut screen = Screen::new();
        screen.is_bare = true;
        screen.update(&[], vec![]);
        let center = console().button(0);
        screen.click(center);
        for above in 0..=NAME_ABOVE as i32 {
            let at = center - vec2(0.0, above as f32);
            screen.update(&[], vec![Event::PointerMoved(at)]);
            assert_eq!(screen.menu.picked, Item::Settings, "{above}");
        }
    }

    #[test]
    fn only_the_screen_above_the_console_closes_it() {
        for is_bare in [false, true] {
            let mut screen = Screen::new();
            screen.is_bare = is_bare;
            screen.update(&[], vec![]);
            let below_button = console().button(0) + vec2(0.0, 30.0);
            for at in [console().hole(), below_button] {
                assert_eq!(screen.click(at), None);
                assert!(screen.menu.is_open(), "{is_bare} {at}");
            }
            screen.click(window().center());
            assert!(!screen.menu.is_open(), "{is_bare}");
        }
    }

    #[test]
    fn a_resting_mouse_does_not_change_what_is_picked() {
        let mut screen = Screen::new();
        let over = console().button(0);
        for at in [over - vec2(5.0, 0.0), over] {
            screen.update(&[], vec![Event::PointerMoved(at)]);
        }
        assert_eq!(screen.menu.picked, Item::Settings);
        screen.update(&[Button::Left], vec![]);
        screen.update(&[], vec![]);
        assert_eq!(screen.menu.picked, Item::Resume);
    }

    #[test]
    fn it_closes_after_moving_away() {
        for button in [Button::South, Button::East] {
            let mut screen = Screen::new();
            assert_eq!(screen.update(&[button], vec![]), None);
            assert!(!screen.menu.is_open());
            // 引っ込む途中は、何も選べない。
            assert_eq!(screen.click(console().power()), None);
            screen.menu.skip(CLOSE);
            assert_eq!(screen.update(&[], vec![]), Some(Change::Closed));
        }
    }

    #[test]
    fn closing_while_opening_turns_back_from_there() {
        let mut menu = Menu::new(None);
        menu.skip(OPEN / 4);
        let before = menu.progress();
        menu.close();
        assert!((menu.progress() - before).abs() < 0.05);
    }

    #[test]
    fn turning_off_while_opening_keeps_opening() {
        let mut menu = Menu::new(None);
        menu.skip(OPEN / 4);
        let before = menu.progress();
        menu.turn_off();
        assert!((menu.progress() - before).abs() < 0.05);
        menu.skip(OPEN);
        assert_eq!(menu.progress(), 1.0);
    }

    #[test]
    fn it_gets_dark_after_the_power_is_off() {
        let mut screen = Screen::new();
        screen.menu.turn_off();
        assert_eq!(screen.update(&[Button::East], vec![]), None);
        screen.menu.close();
        assert_eq!(screen.menu.darkness(), 0.0);
        screen.menu.skip(UNLIT + FADE);
        assert_eq!(screen.update(&[], vec![]), Some(Change::TurnedOff));
    }

    #[test]
    fn the_cartridge_is_hidden_with_the_console() {
        let above = crate::shelf::SHOWN - (console().hole().y - window().bottom());
        assert!(above - console::HEIGHT < CARTRIDGE);
        assert!(above < HIDDEN);
    }

    /// `count` 枚組のディスクで遊んでいるときのメニュー。
    fn screen_with_discs(count: usize) -> Screen {
        let discs: Vec<_> = (1..=count)
            .map(|disc| format!("/G (Disc {disc}).cue").into())
            .collect();
        let sets = crate::sets::group(&discs, |_| Default::default(), |_| None);
        let mut screen = Screen::new();
        let shelf = crate::shelf::Shelf::default();
        let cartridge = shelf.playing(&sets[0], &screen.context);
        screen.menu.set_cartridge(cartridge);
        screen.update(&[], vec![]);
        screen
    }

    fn inserted(screen: &Screen) -> usize {
        let cartridge = screen.menu.cartridge.as_ref().unwrap();
        cartridge.files().inserted()
    }

    #[test]
    fn a_disc_is_changed_and_the_game_goes_on() {
        let mut screen = screen_with_discs(3);
        for button in [Button::Left, Button::Down] {
            assert_eq!(screen.update(&[button], vec![]), None);
        }
        assert_eq!(screen.menu.picked, Item::Disc);
        assert_eq!(screen.update(&[Button::East], vec![]), None);
        // 入れ替わるまでは、ほかのことをしない。
        assert!(!screen.menu.is_open());
        assert_eq!(screen.click(console().power()), None);
        assert_eq!(screen.update(&[Button::South], vec![]), None);
        assert_eq!(inserted(&screen), 0);
        screen.menu.skip(LONG);
        let change = screen.update(&[], vec![]);
        assert_eq!(change, Some(Change::InsertDisc(1)));
        assert_eq!(inserted(&screen), 1);
        screen.menu.skip(CLOSE);
        assert_eq!(screen.update(&[], vec![]), Some(Change::Closed));
    }

    #[test]
    fn choosing_the_inserted_disc_does_nothing() {
        let mut screen = screen_with_discs(2);
        for button in [Button::Left, Button::Up, Button::Up, Button::East] {
            assert_eq!(screen.update(&[button], vec![]), None);
        }
        assert!(screen.menu.is_open() && !screen.menu.discs.is_moving());
        // 選びかけてほかへ移ると、次は、入っているディスクから選び直す。
        for button in [Button::Down, Button::Right, Button::Left, Button::East] {
            screen.update(&[button], vec![]);
        }
        assert!(screen.menu.is_open());
    }

    #[test]
    fn a_disc_can_be_chosen_with_the_mouse() {
        let mut screen = screen_with_discs(2);
        let hole = console().hole();
        assert_eq!(screen.click(hole - vec2(0.0, 20.0)), None);
        assert_eq!(screen.menu.picked, Item::Disc);
        // 札まで動かす間に、「つづける」に変わらない。
        let top = DiscTag::top(hole);
        for y in (top as i32 + 1..hole.y as i32 - 20).rev() {
            let at = pos2(hole.x + 30.0, y as f32);
            screen.update(&[], vec![Event::PointerMoved(at)]);
            assert_eq!(screen.menu.picked, Item::Disc, "{y}");
        }
        assert_eq!(screen.click(pos2(hole.x + 30.0, top + 20.0)), None);
        screen.menu.skip(LONG);
        let change = screen.update(&[], vec![]);
        assert_eq!(change, Some(Change::InsertDisc(1)));
    }

    #[test]
    fn a_single_disc_is_not_an_item() {
        let mut screen = screen_with_discs(1);
        screen.click(console().hole() - vec2(0.0, 20.0));
        assert!(!screen.menu.items().contains(&Item::Disc));
        assert_ne!(screen.menu.picked, Item::Disc);
    }
}
