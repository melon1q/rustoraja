use super::practice_configuration::PracticeElement;
use crate::bms::model::Mode;
use crate::graphics::{Color, Rectangle};
use crate::main_state::{StateMut, StateRef};
use crate::skin::graph::{NoteDistributionKind, PlayedRange, SkinNoteDistributionGraph};
use crate::skin::object::{Canvas, Placement, SkinObject, placed};

/// 一度に表示できる項目の数の上限
const MAX_VISIBLE_ITEMS: usize = 16;
const FONT_SIZE: i32 = 18;
const LINE_HEIGHT: f32 = 22.0;
const JUDGES: [&str; 6] = [
    "PGREAT :", "GREAT  :", "GOOD   :", "BAD    :", "POOR   :", "KPOOR  :",
];

/// プラクティス項目表示用オブジェクト
pub struct SkinPractice {
    placement: Placement,
    /// スキンが表示する項目の数。0 なら、このオブジェクトが全部描く
    visible_items: usize,
    graphs: [SkinNoteDistributionGraph; 3],
    time: i64,
}

impl SkinPractice {
    pub fn new(visible_items: usize) -> Self {
        Self {
            placement: Placement::default(),
            visible_items: visible_items.min(MAX_VISIBLE_ITEMS),
            graphs: NoteDistributionKind::ALL.map(SkinNoteDistributionGraph::new),
            time: 0,
        }
    }

    /// BGAの範囲に描く準備をする
    pub(super) fn prepare_fallback(&mut self, time: i64, region: Rectangle) {
        self.time = time;
        self.placement.region = region;
        self.placement.is_visible = true;
    }

    fn draw_items(&self, canvas: &mut dyn Canvas, state: StateRef) {
        let font = &state.main.config.systemfontpath;
        let font = state.main.fonts.system(font, FONT_SIZE);
        let (Some(font), Some(play)) = (font, state.screen.play()) else {
            return;
        };
        let practice = play.practice();
        let unfocused = if practice.is_horizontal_input_mode() {
            Color::GRAY
        } else {
            Color::CYAN
        };
        let focused = if practice.is_input_turbo() {
            Color::ORANGE
        } else {
            Color::YELLOW
        };
        let region = self.placement.region;
        let x = region.x + region.width / 8.0;
        let top = region.y + region.height * 7.0 / 8.0;
        let line = |index: usize| top - LINE_HEIGHT * index as f32;
        for (index, element) in PracticeElement::ALL.into_iter().enumerate() {
            if practice.is_available(element) {
                let is_focused = practice.selected() == element;
                let color = if is_focused { focused } else { unfocused };
                let y = line(index);
                font.draw(canvas, element.label(), (x, y), color);
                font.draw(canvas, &practice.value(element), (x + 150.0, y), color);
            }
        }
        let is_keyboard = matches!(
            play.mode(),
            Some(Mode::Keyboard24K | Mode::Keyboard24KDouble)
        );
        let help = if play.mode() == Some(Mode::Popn9K) {
            [
                "KEYS: 2/8=UP, 3/7=DOWN, 4=LEFT, 6=RIGHT,",
                "5=TURBO",
                "PRESS 1KEY TO PLAY",
            ]
        } else if is_keyboard {
            [
                "KEYS: F#1/A#1=UP, G1/A1=DOWN, F1=LEFT,",
                "B1=RIGHT, D#1/G#1=TURBO",
                "PRESS C1 TO PLAY",
            ]
        } else {
            [
                "KEYS: SCR=UP/DOWN, 2+SCR=LEFT/RIGHT, 4=TURBO",
                "",
                "PRESS 1KEY TO PLAY",
            ]
        };
        let is_loaded = state.main.resource.media_load_finished();
        let start = is_loaded.then_some(help[2]);
        let second = Some(help[1]).filter(|help| !help.is_empty());
        let second: Vec<_> = second.into_iter().chain(start).collect();
        font.draw(canvas, help[0], (x, line(12) - 12.0), Color::ORANGE);
        let position = (x, line(13) - 12.0);
        font.draw(canvas, &second.join(". "), position, Color::ORANGE);
        for (judge, label) in JUDGES.into_iter().enumerate() {
            let [fast, slow] = [true, false].map(|side| state.screen.judge_count(judge, side));
            let text = format!("{label} {} {fast} {slow}", fast + slow);
            font.draw(canvas, &text, (x + 250.0, line(judge)), Color::WHITE);
        }
    }
}

impl SkinObject for SkinPractice {
    placed!();

    fn prepare(&mut self, time: i64, state: StateRef) {
        self.placement.prepare(time, state, (0.0, 0.0));
        self.time = time;
    }

    fn draw(&mut self, canvas: &mut dyn Canvas, state: &mut StateMut) {
        let Some(play) = state.screen.play_mut() else {
            return;
        };
        if self.visible_items > 0 {
            play.practice_mut()
                .set_visible_item_count(self.visible_items);
            return;
        }
        self.draw_items(canvas, state.as_ref());
        let Some(play) = state.screen.play() else {
            return;
        };
        let property = &play.practice().property;
        let range = PlayedRange::of_practice(property);
        let region = Rectangle {
            height: self.placement.region.height / 4.0,
            ..self.placement.region
        };
        let graph = usize::try_from(property.graphtype).ok();
        if let Some(graph) = graph.and_then(|graph| self.graphs.get_mut(graph)) {
            graph.prepare_in(self.time, region, range);
            graph.draw(canvas, state);
        }
    }
}
