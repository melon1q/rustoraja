use std::collections::BTreeSet;
use std::path::Path;

use super::builder::Builder;
use super::model::{Category, Destination, SkinModel};
use super::reader::{Model, Reader, parse_file};
use super::{play_objects, select_objects};
use crate::Resolution;
use crate::configuration::SkinPreview;
use crate::main_context::{ConfigurationSkinState, PlaySkinState};
use crate::main_state::StateRef;
use crate::skin::lua::SkinLua;
use crate::skin::object::{Reference, SkinImage, SkinObject, SkinSource};
use crate::skin::skin_config::Property;
use crate::skin::skin_files::FileMap;
use crate::skin::skin_header::{
    CustomCategory, CustomFile, CustomItem, CustomNumber, CustomOffset, CustomOption, SkinFormat,
};
use crate::skin::skin_property::{
    OFFSET_ALL, OFFSET_JUDGE_1P, OFFSET_JUDGEDETAIL_1P, OFFSET_NOTES_1P,
};
use crate::skin::skin_property_mapper::skin_customize_index;
use crate::skin::{CustomEvent, CustomTimer, Skin, SkinHeader, SkinType};

/// スキンのデータの書き方
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkinSyntax {
    /// JSON。一部の値を Lua の式で書ける
    Json,
    /// 表を返す Lua スクリプト
    Lua,
}

fn directory(path: &Path) -> &Path {
    path.parent().unwrap_or(Path::new(""))
}

/// ヘッダーだけを読む。スクリプトにはスキンのディレクトリを読むことしかさせない
pub fn load_header(path: &Path, syntax: SkinSyntax) -> Option<SkinHeader> {
    let lua = match syntax {
        SkinSyntax::Json => Ok(None),
        SkinSyntax::Lua => SkinLua::sandboxed(false).map(Some),
    };
    let header = lua
        .map_err(|error| error.to_string())
        .and_then(|lua| read_header(path, lua.as_ref(), None));
    report(path, header)
}

fn report<T>(path: &Path, result: Result<T, String>) -> Option<T> {
    match result {
        Ok(value) => Some(value),
        Err(error) => {
            let path = path.display();
            log::warn!("スキンファイルの読み込み失敗 : {path} : {error}");
            None
        }
    }
}

fn read_header(
    path: &Path,
    lua: Option<&SkinLua>,
    state: Option<StateRef>,
) -> Result<SkinHeader, String> {
    let reader = Reader {
        lua,
        state,
        options: &BTreeSet::new(),
        files: &FileMap::new(),
        path: path.to_path_buf(),
    };
    let model = read_model(&reader)?;
    header(&model, path).ok_or_else(|| "no skin type".to_owned())
}

/// `lua` があれば Lua、なければ JSON として読む
fn read_model(reader: &Reader) -> Result<SkinModel, String> {
    let model = if let Some(lua) = reader.lua {
        let text = |error: mlua::Error| error.to_string();
        lua.set_directory(directory(&reader.path)).map_err(text)?;
        let value = lua.run_file(reader.state, &reader.path).map_err(text)?;
        SkinModel::from_lua(&value, reader)
    } else {
        SkinModel::from_json(&parse_file(&reader.path)?, reader)?
    };
    model.ok_or_else(|| "ルート値がnullです".to_owned())
}

/// 種類の書かれていないスキンなら `None`
fn header(model: &SkinModel, path: &Path) -> Option<SkinHeader> {
    if model.skin_type == -1 {
        return None;
    }
    let skin_type = SkinType::from_id(model.skin_type);
    let mut header = SkinHeader::default();
    header.skin_type = skin_type;
    header.name.clone_from(&model.name);
    header.author.clone_from(&model.author);
    header.path = path.to_path_buf();
    header.format = SkinFormat::Beatoraja;

    let options = model.property.iter().map(|property| {
        let items = property.item.iter();
        let items = items.map(|item| (item.op, item.name.clone())).collect();
        CustomOption::new(&property.name, items, property.default.clone())
    });
    header.options = options.collect();
    let directory = directory(path).display();
    let files = model.filepath.iter().map(|file| CustomFile {
        name: file.name.clone(),
        path: format!("{directory}/{}", file.path),
        default: file.default.clone(),
        selected: None,
    });
    header.files = files.collect();
    let offsets = model.offset.iter().map(|offset| {
        let editable = [offset.x, offset.y, offset.w, offset.h, offset.r, offset.a];
        CustomOffset::new(&offset.name, offset.id, editable)
    });
    header.offsets = offsets.collect();
    if skin_type.is_some_and(SkinType::is_play) {
        let (on, off) = (true, false);
        header.offsets.extend([
            CustomOffset::new("All offset(%)", OFFSET_ALL, [on, on, on, on, off, off]),
            CustomOffset::new(
                "Notes offset",
                OFFSET_NOTES_1P,
                [off, off, off, on, off, off],
            ),
            CustomOffset::new("Judge offset", OFFSET_JUDGE_1P, [on, on, on, on, off, on]),
            CustomOffset::new(
                "Judge Detail offset",
                OFFSET_JUDGEDETAIL_1P,
                [on, on, on, on, off, on],
            ),
        ]);
    }
    let numbers = model.number.iter();
    let numbers = numbers
        .map(|number| CustomNumber::new(&number.name, number.min, number.max, number.default));
    header.numbers = numbers.collect();
    let categories = model.category.iter();
    header.categories = categories
        .map(|category| custom_category(model, category))
        .collect();
    Some(header)
}

/// 項目の名前ごとに、その名前を書いた最後のものを入れる
fn custom_category(model: &SkinModel, category: &Category) -> CustomCategory {
    let options = model.property.iter().map(|item| &item.category);
    let options = options.enumerate();
    let options = options.map(|(index, name)| (name, CustomItem::Option(index)));
    let files = model.filepath.iter().map(|item| &item.category).enumerate();
    let files = files.map(|(index, name)| (name, CustomItem::File(index)));
    let offsets = model.offset.iter().map(|item| &item.category).enumerate();
    let offsets = offsets.map(|(index, name)| (name, CustomItem::Offset(index)));
    let numbers = model.number.iter().map(|item| &item.category).enumerate();
    let numbers = numbers.map(|(index, name)| (name, CustomItem::Number(index)));
    let all = options.chain(files).chain(offsets).chain(numbers);
    let all = all.collect::<Vec<_>>();
    let items = category.item.iter().filter_map(|name| {
        let mut all = all.iter().rev();
        let (_, item) = all.find(|(other, _)| other.as_ref() == Some(name))?;
        Some(*item)
    });
    CustomCategory {
        name: category.name.clone(),
        items: items.collect(),
    }
}

/// `state` の画面に表示するスキンを読む
pub fn load(
    path: &Path,
    syntax: SkinSyntax,
    skin_type: SkinType,
    property: &Property,
    state: StateRef,
) -> Option<Skin> {
    report(path, try_load(path, syntax, skin_type, property, state))
}

fn try_load(
    path: &Path,
    syntax: SkinSyntax,
    skin_type: SkinType,
    property: &Property,
    state: StateRef,
) -> Result<Skin, String> {
    let text = |error: mlua::Error| error.to_string();
    let lua = SkinLua::new(syntax == SkinSyntax::Json).map_err(text)?;
    lua.export_state().map_err(text)?;
    let is_lua = syntax == SkinSyntax::Lua;
    let mut header = read_header(path, is_lua.then_some(&lua), Some(state))?;
    header.apply(property)?;
    let files = header.files.iter();
    let files = files.filter_map(|file| Some((file.path.clone(), file.selected.clone()?)));
    let files = files.collect::<FileMap>();
    lua.set_directory(directory(path)).map_err(text)?;
    lua.export_skin_config(&header, property, directory(path), &files)
        .map_err(text)?;
    let options = header.enabled_options().into_iter().collect();
    let reader = Reader {
        lua: Some(&lua),
        state: Some(state),
        options: &options,
        files: &files,
        path: path.to_path_buf(),
    };
    let model = if is_lua {
        read_model(&reader)?
    } else {
        let model = SkinModel::from_json(&parse_file(path)?, &reader)?;
        model.ok_or_else(|| "ルート値がnullです".to_owned())?
    };
    Ok(build(header, &model, skin_type, property, &files, state))
}

fn build(
    mut header: SkinHeader,
    model: &SkinModel,
    skin_type: SkinType,
    property: &Property,
    files: &FileMap,
    state: StateRef,
) -> Skin {
    let mut resolutions = Resolution::ALL.into_iter();
    let source = resolutions.find(|size| (size.width(), size.height()) == (model.w, model.h));
    header.set_resolutions(
        source.unwrap_or(Resolution::Hd),
        state.main.config.resolution,
    );
    let path = header.path.clone();
    let mut skin = Skin::new(header);
    let options = skin.header.options.iter().flat_map(|option| {
        let selected = option.selected_option();
        let items = option.items.iter();
        items.map(move |(id, _)| (*id, *id == selected))
    });
    skin.options = options.collect();
    let offsets = skin.header.offsets.iter();
    let offsets = offsets.map(|offset| (offset.id, offset.offset.clone().unwrap_or_default()));
    skin.offsets = offsets.collect();
    skin.state.fadeout = model.fadeout.into();
    skin.state.input = model.input.into();
    skin.state.scene = model.scene.into();
    if skin_type.is_play() {
        skin.state.play = Some(PlaySkinState::default());
    }
    if skin_type == SkinType::SkinSelect {
        skin.state.configuration = Some(configuration(model));
    }

    let mut builder = Builder::new(model, skin, state, directory(&path), files);
    builder.notes_offset_center = property.notes_offset_center();
    for destination in &model.destination {
        let mut destination = destination.clone();
        if let Some(mut object) = object(&mut builder, skin_type, &mut destination) {
            builder.place(&mut *object, &destination);
            builder.skin.add_boxed(object);
        }
    }
    let mut skin = builder.skin;
    for event in &model.custom_events {
        if let Some(action) = &event.action {
            let condition = event.condition.clone();
            let event = CustomEvent::new(event.id, action.clone(), condition, event.min_interval);
            skin.add_event(event);
        }
    }
    for timer in &model.custom_timers {
        skin.add_timer(CustomTimer {
            id: timer.id,
            function: timer.timer.clone(),
        });
    }
    skin
}

fn object(
    builder: &mut Builder,
    skin_type: SkinType,
    destination: &mut Destination,
) -> Option<Box<dyn SkinObject>> {
    // 負の番号は、楽曲の画像など
    if let Ok(id @ ..=-1) = destination.id.parse::<i32>() {
        let reference = Reference::from_id(id.wrapping_neg());
        return Some(Box::new(SkinImage::from(SkinSource::Reference(reference))));
    }
    if destination.id.is_empty() {
        return None;
    }
    let object = builder.object(&destination.id);
    object.or_else(|| match skin_type {
        SkinType::MusicSelect => select_objects::object(builder, &destination.id),
        SkinType::SkinSelect => {
            let preview = builder.model.skinpreview.as_ref()?;
            (preview.id == destination.id).then(|| Box::new(SkinPreview::default()) as _)
        }
        kind if kind.is_play() => play_objects::object(builder, destination),
        _ => None,
    })
}

fn configuration(model: &SkinModel) -> ConfigurationSkinState {
    // 項目を選ぶボタンの数
    let buttons = || {
        let images = model.image.iter().map(|image| &image.act);
        let events = images.chain(model.imageset.iter().map(|images| &images.act));
        let ids = events.filter_map(|event| event.as_ref()?.id());
        ids.filter_map(skin_customize_index)
            .map(|index| index + 1)
            .max()
    };
    let Some(select) = &model.skin_select else {
        return ConfigurationSkinState::default();
    };
    ConfigurationSkinState {
        sample_bms: select.custom_bms.clone(),
        default_category: select.default_category,
        property_count: match usize::try_from(select.custom_property_count) {
            Ok(count @ 1..) => count,
            _ => buttons().unwrap_or(0),
        },
        offset_style: select.custom_offset_style,
    }
}
