use super::{BmsModel, LongNoteType, TotalType, parse_int62};
use crate::java_text::{parse_double, parse_int, parse_int_radix};

type Command = fn(&mut BmsModel, &str) -> Result<(), &'static str>;

/// 番号を持たないヘッダー。順番は Java の `CommandWord` と同じ
pub(super) const COMMAND_WORDS: [(&str, Command); 19] = [
    ("PLAYER", |model, arg| {
        let player = parse_int(arg).ok_or("#PLAYERに数字が定義されていません")?;
        if !(1..3).contains(&player) {
            return Err("#PLAYERに規定外の数字が定義されています");
        }
        model.player = player;
        Ok(())
    }),
    ("GENRE", |model, arg| set(&mut model.genre, arg)),
    ("TITLE", |model, arg| set(&mut model.title, arg)),
    ("SUBTITLE", |model, arg| set(&mut model.subtitle, arg)),
    ("ARTIST", |model, arg| set(&mut model.artist, arg)),
    ("SUBARTIST", |model, arg| set(&mut model.subartist, arg)),
    ("PLAYLEVEL", |model, arg| set(&mut model.playlevel, arg)),
    ("RANK", |model, arg| {
        let rank = parse_int(arg).ok_or("#RANKに数字が定義されていません")?;
        if !(0..5).contains(&rank) {
            return Err("#RANKに規定外の数字が定義されています");
        }
        model.set_bms_rank(rank);
        Ok(())
    }),
    ("DEFEXRANK", |model, arg| {
        let rank = parse_int(arg).ok_or("#DEFEXRANKに数字が定義されていません")?;
        if rank < 1 {
            return Err("#DEFEXRANK 1未満はサポートしていません");
        }
        model.set_bms_defex_rank(rank);
        Ok(())
    }),
    ("TOTAL", |model, arg| {
        let total = parse_double(arg).ok_or("#TOTALに数字が定義されていません")?;
        if total.is_nan() || total <= 0.0 {
            return Err("#TOTALが0以下です");
        }
        model.total = total;
        model.total_type = TotalType::Bms;
        Ok(())
    }),
    ("VOLWAV", |model, arg| {
        model.volwav = parse_int(arg).ok_or("#VOLWAVに数字が定義されていません")?;
        Ok(())
    }),
    ("STAGEFILE", |model, arg| {
        set_path(&mut model.stagefile, arg)
    }),
    ("BACKBMP", |model, arg| set_path(&mut model.backbmp, arg)),
    ("PREVIEW", |model, arg| set_path(&mut model.preview, arg)),
    ("LNOBJ", |model, arg| {
        let value = if model.base() == 62 {
            let mut chars = arg.chars();
            let (Some(c1), Some(c2)) = (chars.next(), chars.next()) else {
                return Err("#LNOBJは不十分な定義です");
            };
            parse_int62(c1, c2)
        } else {
            parse_int_radix(&arg.to_uppercase(), 36)
        };
        model.lnobj = value.ok_or("#LNOBJに数字が定義されていません")?;
        Ok(())
    }),
    ("LNMODE", |model, arg| {
        let lnmode = parse_int(arg).ok_or("#LNMODEに数字が定義されていません")?;
        model.lnmode = LongNoteType::of(lnmode).ok_or("#LNMODEに無効な数字が定義されています")?;
        Ok(())
    }),
    ("DIFFICULTY", |model, arg| {
        model.difficulty = parse_int(arg).ok_or("#DIFFICULTYに数字が定義されていません")?;
        Ok(())
    }),
    ("BANNER", |model, arg| set_path(&mut model.banner, arg)),
    ("COMMENT", |_, _| Ok(())),
];

fn set(field: &mut String, arg: &str) -> Result<(), &'static str> {
    *field = arg.into();
    Ok(())
}

fn set_path(field: &mut String, arg: &str) -> Result<(), &'static str> {
    *field = arg.replace('\\', "/");
    Ok(())
}
