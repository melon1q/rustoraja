//! JSON/Lua スキンのデータ
//!
//! 名前は JSON のメンバー名、または Lua の表のキー。書かれていなければ、ここの既定の値を使う

use mlua::Value;

use super::reader::{DestinationOption, FontFallback, Model, Reader};
use crate::gdx_json::JsonValue;
use crate::skin::property::{
    BooleanProperty, Event, FloatProperty, IntegerProperty, StringProperty, TimerProperty, Writer,
};

macro_rules! or_default {
    () => {
        Default::default()
    };
    ($default:expr) => {
        $default
    };
}

macro_rules! key {
    ($field:ident) => {
        stringify!($field)
    };
    ($field:ident $key:literal) => {
        $key
    };
}

/// `conditional` なら、条件で選ぶ配列や、他のファイルを代わりに書ける
macro_rules! model {
    ($($(#[$meta:meta])* $kind:ident $name:ident {
        $($(#[$doc:meta])* $field:ident $([$key:literal])? : $type:ty $(= $default:expr)?,)*
    })*) => { $(
        $(#[$meta])*
        #[derive(Clone)]
        pub struct $name {
            $($(#[$doc])* pub $field: $type,)*
        }

        impl Default for $name {
            fn default() -> Self {
                Self {
                    $($field: or_default!($($default)?),)*
                }
            }
        }

        impl Model for $name {
            const IS_CONDITIONAL_IN_ARRAY: bool = model!(@is $kind);

            fn from_json(value: &JsonValue, reader: &Reader) -> Result<Option<Self>, String> {
                let is_conditional = model!(@is $kind) || model!(@is_object $kind);
                if is_conditional {
                    match value {
                        JsonValue::Array(branches) => {
                            let value = reader.branch(branches);
                            return value.map_or(Ok(None), |value| Self::from_json(value, reader));
                        }
                        JsonValue::Object(_) if value.has("include") => {
                            return reader.include(value);
                        }
                        _ => {}
                    }
                } else if !matches!(value, JsonValue::Object(_)) {
                    return match value {
                        JsonValue::Null => Ok(None),
                        _ => Err(format!("{}: {value:?}", stringify!($name))),
                    };
                }
                let mut model = Self::default();
                for (name, value) in value.members() {
                    match name {
                        $(key!($field $($key)?) => {
                            if let Some(value) = <$type as Model>::from_json(value, reader)? {
                                model.$field = value;
                            }
                        })*
                        _ => {}
                    }
                }
                Ok(Some(model))
            }

            fn from_lua(value: &Value, reader: &Reader) -> Option<Self> {
                let mut model = Self::default();
                let Some(table) = value.as_table() else {
                    return Some(model);
                };
                $(
                    let value = table.raw_get::<Value>(key!($field $($key)?));
                    let value = value.ok().filter(|value| !value.is_nil());
                    let value = value.and_then(|value| Model::from_lua(&value, reader));
                    if let Some(value) = value {
                        model.$field = value;
                    }
                )*
                Some(model)
            }
        }
    )* };
    (@is conditional) => { true };
    (@is $kind:ident) => { false };
    (@is_object conditional_object) => { true };
    (@is_object $kind:ident) => { false };
}

model! {
    plain SkinModel {
        skin_type["type"]: i32 = -1,
        name: String,
        author: String,
        w: i32 = 1280,
        h: i32 = 720,
        fadeout: i32,
        input: i32,
        scene: i32,
        close: i32,
        loadend: i32,
        playstart: i32,
        judgetimer: i32 = 1,
        finishmargin: i32,
        category: Vec<Category>,
        property: Vec<Property>,
        filepath: Vec<Filepath>,
        offset: Vec<Offset>,
        number: Vec<CustomNumber>,
        source: Vec<Source>,
        font: Vec<Font>,
        image: Vec<Image>,
        imageset: Vec<ImageSet>,
        value: Vec<Number>,
        floatvalue: Vec<FloatNumber>,
        text: Vec<Text>,
        slider: Vec<Slider>,
        graph: Vec<Graph>,
        gaugegraph: Vec<GaugeGraph>,
        judgegraph: Vec<JudgeGraph>,
        bpmgraph: Vec<BpmGraph>,
        hiterrorvisualizer: Vec<HitErrorVisualizer>,
        timingvisualizer: Vec<TimingVisualizer>,
        timingdistributiongraph: Vec<TimingDistributionGraph>,
        note: Option<NoteSet>,
        gauge: Option<Gauge>,
        hidden_cover["hiddenCover"]: Vec<HiddenCover>,
        lift_cover["liftCover"]: Vec<LiftCover>,
        bga: Option<Marker>,
        skinpreview: Option<Marker>,
        practice: Option<Practice>,
        judge: Vec<Judge>,
        songlist: Option<SongList>,
        pmchara: Vec<PmChara>,
        skin_select["skinSelect"]: Option<SkinSelect>,
        custom_events["customEvents"]: Vec<CustomEvent>,
        custom_timers["customTimers"]: Vec<CustomTimer>,
        destination: Vec<Destination>,
    }

    conditional Property {
        category: Option<String>,
        name: String,
        item: Vec<PropertyItem>,
        default["def"]: Option<String>,
    }

    plain PropertyItem {
        name: String,
        op: i32,
    }

    conditional Filepath {
        category: Option<String>,
        name: String,
        path: String,
        default["def"]: Option<String>,
    }

    conditional Offset {
        category: Option<String>,
        name: String,
        id: i32,
        x: bool,
        y: bool,
        w: bool,
        h: bool,
        r: bool,
        a: bool,
    }

    /// スキン設定画面で編集する数値オプション
    plain CustomNumber {
        category: Option<String>,
        name: String,
        min: i32,
        max: i32,
        default["def"]: i32,
    }

    plain Category {
        name: String,
        item: Vec<String>,
    }

    conditional Source {
        id: String,
        path: Option<String>,
    }

    conditional Font {
        id: String,
        path: String,
        fallback: Vec<FontFallback>,
        font_type["type"]: i32,
    }

    conditional Image {
        id: String,
        src: String,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        divx: i32 = 1,
        divy: i32 = 1,
        timer: Option<TimerProperty>,
        cycle: i32,
        len: i32,
        reference["ref"]: i32,
        act: Option<Event>,
        click: i32,
    }

    conditional ImageSet {
        id: String,
        reference["ref"]: i32,
        value: Option<IntegerProperty>,
        images: Vec<String>,
        act: Option<Event>,
        click: i32,
    }

    /// 整数
    conditional Number {
        id: String,
        src: String,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        divx: i32 = 1,
        divy: i32 = 1,
        timer: Option<TimerProperty>,
        cycle: i32,
        align: i32,
        digit: i32,
        padding: i32,
        zeropadding: i32,
        space: i32,
        reference["ref"]: i32,
        value: Option<IntegerProperty>,
        offset: Vec<Number>,
    }

    /// 小数
    conditional FloatNumber {
        id: String,
        src: String,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        divx: i32 = 1,
        divy: i32 = 1,
        timer: Option<TimerProperty>,
        cycle: i32,
        align: i32,
        fraction_digits["fketa"]: i32,
        integer_digits["iketa"]: i32,
        gain: f32 = 1.0,
        is_sign_visible["isSignvisible"]: bool,
        zeropadding: i32,
        space: i32,
        reference["ref"]: i32,
        value: Option<FloatProperty>,
        offset: Vec<Number>,
    }

    conditional Text {
        id: String,
        font: String,
        size: i32,
        align: i32,
        reference["ref"]: i32,
        value: Option<StringProperty>,
        event: Option<Writer<String>>,
        constant_text["constantText"]: String,
        editable: bool,
        wrapping: bool,
        overflow: i32,
        outline_color["outlineColor"]: String = "ffffff00".to_owned(),
        outline_width["outlineWidth"]: f32,
        shadow_color["shadowColor"]: String = "ffffff00".to_owned(),
        shadow_offset_x["shadowOffsetX"]: f32,
        shadow_offset_y["shadowOffsetY"]: f32,
        shadow_smoothness["shadowSmoothness"]: f32,
    }

    conditional Slider {
        id: String,
        src: String,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        divx: i32 = 1,
        divy: i32 = 1,
        timer: Option<TimerProperty>,
        cycle: i32,
        angle: i32,
        range: i32,
        slider_type["type"]: i32,
        changeable: bool = true,
        value: Option<FloatProperty>,
        event: Option<Writer<f32>>,
        is_number["isRefNum"]: bool,
        min: i32,
        max: i32,
    }

    conditional Graph {
        id: String,
        src: String,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        divx: i32 = 1,
        divy: i32 = 1,
        timer: Option<TimerProperty>,
        cycle: i32,
        angle: i32 = 1,
        graph_type["type"]: i32,
        value: Option<FloatProperty>,
        is_number["isRefNum"]: bool,
        min: i32,
        max: i32,
    }

    conditional GaugeGraph {
        id: String,
        color: Option<Vec<String>>,
        assist_clear_background["assistClearBGColor"]: String = "440044".to_owned(),
        assist_easy_fail_background["assistAndEasyFailBGColor"]: String = "004444".to_owned(),
        groove_fail_background["grooveFailBGColor"]: String = "004400".to_owned(),
        groove_clear_background["grooveClearAndHardBGColor"]: String = "440000".to_owned(),
        ex_hard_background["exHardBGColor"]: String = "444400".to_owned(),
        hazard_background["hazardBGColor"]: String = "444444".to_owned(),
        assist_clear_line["assistClearLineColor"]: String = "ff00ff".to_owned(),
        assist_easy_fail_line["assistAndEasyFailLineColor"]: String = "00ffff".to_owned(),
        groove_fail_line["grooveFailLineColor"]: String = "00ff00".to_owned(),
        groove_clear_line["grooveClearAndHardLineColor"]: String = "ff0000".to_owned(),
        ex_hard_line["exHardLineColor"]: String = "ffff00".to_owned(),
        hazard_line["hazardLineColor"]: String = "cccccc".to_owned(),
        borderline["borderlineColor"]: String = "ff0000".to_owned(),
        border["borderColor"]: String = "440000".to_owned(),
    }

    conditional JudgeGraph {
        id: String,
        graph_type["type"]: i32,
        background_off["backTexOff"]: i32,
        delay: i32 = 500,
        order_reverse["orderReverse"]: i32,
        no_gap["noGap"]: i32,
        no_gap_x["noGapX"]: i32,
    }

    plain BpmGraph {
        id: String,
        delay: i32,
        line_width["lineWidth"]: i32 = 2,
        main["mainBPMColor"]: String = "00ff00".to_owned(),
        min["minBPMColor"]: String = "0000ff".to_owned(),
        max["maxBPMColor"]: String = "ff0000".to_owned(),
        other["otherBPMColor"]: String = "ffff00".to_owned(),
        stop["stopLineColor"]: String = "ff00ff".to_owned(),
        transition["transitionLineColor"]: String = "7f7f7f".to_owned(),
    }

    conditional HitErrorVisualizer {
        id: String,
        width: i32 = 301,
        judge_width_millis["judgeWidthMillis"]: i32 = 150,
        line_width["lineWidth"]: i32 = 1,
        color_mode["colorMode"]: i32 = 1,
        hiterror_mode["hiterrorMode"]: i32 = 1,
        ema_mode["emaMode"]: i32 = 1,
        line_color["lineColor"]: String = "99CCFF80".to_owned(),
        center_color["centerColor"]: String = "FFFFFFFF".to_owned(),
        pg["PGColor"]: String = "99CCFF80".to_owned(),
        gr["GRColor"]: String = "F2CB3080".to_owned(),
        gd["GDColor"]: String = "14CC8f80".to_owned(),
        bd["BDColor"]: String = "FF1AB380".to_owned(),
        pr["PRColor"]: String = "CC292980".to_owned(),
        ema_color["emaColor"]: String = "FF0000FF".to_owned(),
        alpha: f32 = 0.1,
        window_length["windowLength"]: i32 = 30,
        transparent: i32,
        draw_decay["drawDecay"]: i32 = 1,
    }

    conditional TimingVisualizer {
        id: String,
        width: i32 = 301,
        judge_width_millis["judgeWidthMillis"]: i32 = 150,
        line_width["lineWidth"]: i32 = 1,
        line_color["lineColor"]: String = "00FF00FF".to_owned(),
        center_color["centerColor"]: String = "FFFFFFFF".to_owned(),
        pg["PGColor"]: String = "000088FF".to_owned(),
        gr["GRColor"]: String = "008800FF".to_owned(),
        gd["GDColor"]: String = "888800FF".to_owned(),
        bd["BDColor"]: String = "880000FF".to_owned(),
        pr["PRColor"]: String = "000000FF".to_owned(),
        transparent: i32,
        draw_decay["drawDecay"]: i32 = 1,
    }

    conditional TimingDistributionGraph {
        id: String,
        width: i32 = 301,
        line_width["lineWidth"]: i32 = 1,
        graph_color["graphColor"]: String = "00FF00FF".to_owned(),
        average_color["averageColor"]: String = "FFFFFFFF".to_owned(),
        deviation_color["devColor"]: String = "FFFFFFFF".to_owned(),
        pg["PGColor"]: String = "000088FF".to_owned(),
        gr["GRColor"]: String = "008800FF".to_owned(),
        gd["GDColor"]: String = "888800FF".to_owned(),
        bd["BDColor"]: String = "880000FF".to_owned(),
        pr["PRColor"]: String = "000000FF".to_owned(),
        draw_average["drawAverage"]: i32 = 1,
        draw_deviation["drawDev"]: i32 = 1,
    }

    conditional_object NoteSet {
        id: String,
        note: Vec<String>,
        lnstart: Vec<String>,
        lnend: Vec<String>,
        lnbody: Vec<String>,
        lnbody_active["lnbodyActive"]: Vec<String>,
        lnactive: Vec<String>,
        hcnstart: Vec<String>,
        hcnend: Vec<String>,
        hcnbody: Vec<String>,
        hcnactive: Vec<String>,
        hcnbody_active["hcnbodyActive"]: Vec<String>,
        hcndamage: Vec<String>,
        hcnbody_miss["hcnbodyMiss"]: Vec<String>,
        hcnreactive: Vec<String>,
        hcnbody_reactive["hcnbodyReactive"]: Vec<String>,
        mine: Vec<String>,
        dst: Vec<Animation>,
        dst2: Option<i32>,
        expansionrate: Vec<i32> = vec![100, 100],
        size: Vec<f32>,
        group: Vec<Destination>,
        bpm: Vec<Destination>,
        stop: Vec<Destination>,
        time: Vec<Destination>,
    }

    conditional_object Gauge {
        id: String,
        nodes: Vec<String>,
        parts: i32 = 50,
        gauge_type["type"]: i32,
        range: i32 = 3,
        cycle: i32 = 33,
        starttime: i32,
        endtime: i32 = 500,
    }

    plain HiddenCover {
        id: String,
        src: String,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        divx: i32 = 1,
        divy: i32 = 1,
        timer: Option<TimerProperty>,
        cycle: i32,
        disappear_line["disapearLine"]: i32 = -1,
        is_linked_to_lift["isDisapearLineLinkLift"]: bool = true,
    }

    plain LiftCover {
        id: String,
        src: String,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        divx: i32 = 1,
        divy: i32 = 1,
        timer: Option<TimerProperty>,
        cycle: i32,
        disappear_line["disapearLine"]: i32 = -1,
        is_linked_to_lift["isDisapearLineLinkLift"]: bool,
    }

    /// 場所だけを決めるもの
    conditional_object Marker {
        id: String,
    }

    /// プラクティスの設定を描く範囲
    conditional_object Practice {
        id: String,
        visible_items["visibleItems"]: i32 = 10,
    }

    conditional Judge {
        id: String,
        index: i32,
        images: Vec<Destination>,
        numbers: Vec<Destination>,
        shift: bool,
    }

    conditional_object SongList {
        id: String,
        center: i32,
        clickable: Vec<i32>,
        listoff: Vec<Destination>,
        liston: Vec<Destination>,
        text: Vec<Destination>,
        level: Vec<Destination>,
        lamp: Vec<Destination>,
        playerlamp: Vec<Destination>,
        rivallamp: Vec<Destination>,
        trophy: Vec<Destination>,
        label: Vec<Destination>,
        graph: Option<Destination>,
    }

    conditional Destination {
        id: String,
        blend: i32,
        filter: i32,
        timer: Option<TimerProperty>,
        loop_time["loop"]: i32,
        center: i32,
        offset: i32,
        /// 大きさのオフセットの基準。1-9: テンキーの位置、0: 従来どおり。回転の中心とは別のもの
        offsetcenter: i32,
        offsets: Vec<i32>,
        stretch: i32 = -1,
        op: Vec<DestinationOption>,
        draw: Option<BooleanProperty>,
        dst: Vec<Animation>,
        mouse_rect["mouseRect"]: Option<Rect>,
    }

    plain Rect {
        x: i32,
        y: i32,
        w: i32,
        h: i32,
    }

    /// 書かれていない値は、一つ前の値を引き継ぐ
    conditional Animation {
        time: Option<i32>,
        x: Option<i32>,
        y: Option<i32>,
        w: Option<i32>,
        h: Option<i32>,
        clip_x: Option<i32>,
        clip_y: Option<i32>,
        clip_w: Option<i32>,
        clip_h: Option<i32>,
        acc: Option<i32>,
        a: Option<i32>,
        r: Option<i32>,
        g: Option<i32>,
        b: Option<i32>,
        angle: Option<i32>,
    }

    plain PmChara {
        id: String,
        src: String,
        color: i32 = 1,
        chara_type["type"]: Option<i32>,
        side: i32 = 1,
    }

    conditional_object SkinSelect {
        custom_bms["customBMS"]: Vec<String>,
        default_category["defaultCategory"]: i32,
        custom_property_count["customPropertyCount"]: i32 = -1,
        custom_offset_style["customOffsetStyle"]: i32,
    }

    conditional CustomEvent {
        id: i32,
        action: Option<Event>,
        condition: Option<BooleanProperty>,
        min_interval["minInterval"]: i32,
    }

    conditional CustomTimer {
        id: i32,
        timer: Option<TimerProperty>,
    }
}

impl Animation {
    /// 書かれていない値を、一つ前の値で埋める
    pub fn or(&self, previous: &Self) -> Self {
        Self {
            time: self.time.or(previous.time),
            x: self.x.or(previous.x),
            y: self.y.or(previous.y),
            w: self.w.or(previous.w),
            h: self.h.or(previous.h),
            clip_x: self.clip_x.or(previous.clip_x),
            clip_y: self.clip_y.or(previous.clip_y),
            clip_w: self.clip_w.or(previous.clip_w),
            clip_h: self.clip_h.or(previous.clip_h),
            acc: self.acc.or(previous.acc),
            a: self.a.or(previous.a),
            r: self.r.or(previous.r),
            g: self.g.or(previous.g),
            b: self.b.or(previous.b),
            angle: self.angle.or(previous.angle),
        }
    }
}
