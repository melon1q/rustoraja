use std::fs;
use std::path::Path;

use encoding_rs::SHIFT_JIS;

use super::commands::{Commands, skin_path};
use crate::Resolution;
use crate::main_state::StateRef;
use crate::skin::skin_config::Property;
use crate::skin::skin_header::{CustomFile, CustomOffset, CustomOption};
use crate::skin::skin_property::{
    OFFSET_ALL, OFFSET_JUDGE_1P, OFFSET_JUDGEDETAIL_1P, OFFSET_NOTES_1P,
};
use crate::skin::{SkinHeader, SkinType};

/// Reads an LR2 header, applies saved customizations, and returns the option
/// state needed when processing the skin's remaining CSV commands.
pub fn load_header(
    path: &Path,
    root: &str,
    property: &Property,
    state: Option<StateRef<'_>>,
) -> Result<(SkinHeader, Commands), String> {
    let bytes = fs::read(path).map_err(|error| error.to_string())?;
    let (text, _) = SHIFT_JIS.decode_without_bom_handling(&bytes);
    let mut header = SkinHeader::default();
    header.path = path.to_owned();
    let mut commands = Commands::default();
    for line in text.split(['\r', '\n']) {
        if let Some(fields) = commands.process_line(line, state) {
            let _ = parse_command(&mut header, root, &fields);
        }
    }
    header.apply(property)?;
    for option in &header.options {
        for (id, _) in &option.items {
            commands
                .options
                .insert(*id, *id == option.selected_option());
        }
    }
    Ok((header, commands))
}

fn parse_command(header: &mut SkinHeader, root: &str, fields: &[&str]) -> Option<()> {
    let number = |index: usize| crate::java_text::parse_int(fields.get(index)?);
    let text = |index: usize| fields.get(index).copied().unwrap_or_default();
    match fields[0].to_ascii_uppercase().as_str() {
        "#INFORMATION" => {
            header.skin_type = SkinType::from_id(number(1)?);
            header.name = text(2).to_owned();
            header.author = text(3).to_owned();
            if header.skin_type.is_some_and(SkinType::is_play) {
                play_defaults(header);
            }
        }
        "#RESOLUTION" => {
            let resolutions = [
                Resolution::Sd,
                Resolution::Hd,
                Resolution::FullHd,
                Resolution::UltraHd,
            ];
            header.resolution = *resolutions.get(usize::try_from(number(1)?).ok()?)?;
        }
        "#CUSTOMOPTION" => {
            let start = number(2)?;
            let items = fields[3..]
                .iter()
                .filter(|name| !name.is_empty())
                .enumerate()
                .map(|(index, name)| (start.wrapping_add(index as i32), (*name).to_owned()))
                .collect();
            header.options.push(CustomOption::new(text(1), items, None));
        }
        "#CUSTOMFILE" => {
            header.files.push(CustomFile {
                name: fields.get(1)?.to_string(),
                path: skin_path(root, fields.get(2)?),
                default: fields.get(3).map(|name| (*name).to_owned()),
                selected: None,
            });
        }
        "#CUSTOMOFFSET" => {
            let mut editable = [true; 6];
            for (index, value) in editable
                .iter_mut()
                .enumerate()
                .take(fields.len().saturating_sub(3))
            {
                *value = number(index + 3)? > 0;
            }
            header
                .offsets
                .push(CustomOffset::new(text(1), number(2)?, editable));
        }
        "#CUSTOMOPTION_ADDITION_SETTING" => {
            for (index, name) in ["BGA Size", "Ghost", "Score Graph", "Judge Detail"]
                .iter()
                .enumerate()
            {
                let value: String = fields
                    .get(index + 1)?
                    .chars()
                    .filter(|c| c.is_ascii_digit() || *c == '-')
                    .collect();
                if value == "0" {
                    if let Some(position) = header
                        .options
                        .iter()
                        .rposition(|option| option.name == *name)
                    {
                        header.options.remove(position);
                    }
                }
            }
        }
        _ => {}
    }
    Some(())
}

fn play_defaults(header: &mut SkinHeader) {
    let option = |name: &str, start: i32, labels: &[&str]| {
        let items = labels
            .iter()
            .enumerate()
            .map(|(i, label)| (start + i as i32, (*label).to_owned()))
            .collect();
        CustomOption::new(name, items, None)
    };
    header.options.extend([
        option("BGA Size", 30, &["Normal", "Extend"]),
        option("Ghost", 34, &["Off", "Type A", "Type B", "Type C"]),
        option("Score Graph", 38, &["Off", "On"]),
        option("Judge Detail", 1997, &["Off", "EARLY/LATE", "+-ms"]),
    ]);
    header.offsets.extend([
        CustomOffset::new(
            "All offset(%)",
            OFFSET_ALL,
            [true, true, true, true, false, false],
        ),
        CustomOffset::new(
            "Notes offset",
            OFFSET_NOTES_1P,
            [false, false, false, true, false, false],
        ),
        CustomOffset::new(
            "Judge offset",
            OFFSET_JUDGE_1P,
            [true, true, true, true, false, true],
        ),
        CustomOffset::new(
            "Judge Detail offset",
            OFFSET_JUDGEDETAIL_1P,
            [true, true, true, true, false, true],
        ),
    ]);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::skin::skin_config::SkinOption;

    #[test]
    fn reads_ms932_header_and_applies_options() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("test.lr2skin");
        let source = "#INFORMATION,0,テスト,作者\r\n#RESOLUTION,2\r\n#CUSTOMOPTION_ADDITION_SETTING,0,1,0,1\r\n#CUSTOMOPTION,Color,900,Blue,,Red,\r\n#CUSTOMFILE,Background,LR2files\\Theme\\bg\\*.png,default.png\r\n#CUSTOMOFFSET,Extra,500,0,1\r\n#SETOPTION,100,1\r\n#IF,100\r\n#CUSTOMOPTION,Active,910,Yes\r\n#ELSE\r\n#CUSTOMOPTION,Inactive,911,No\r\n#ENDIF";
        let (encoded, _, _) = SHIFT_JIS.encode(source);
        fs::write(&path, encoded.as_ref()).unwrap();
        let mut property = Property::default();
        property.option.push(SkinOption {
            name: Some("Color".to_owned()),
            value: 901,
        });
        let (header, commands) = load_header(&path, "skin", &property, None).unwrap();
        assert_eq!(header.name, "テスト");
        assert_eq!(header.author, "作者");
        assert_eq!(header.skin_type, Some(SkinType::Play7Keys));
        assert_eq!(header.resolution, Resolution::FullHd);
        assert_eq!(
            header
                .options
                .iter()
                .map(|option| option.name.as_str())
                .collect::<Vec<_>>(),
            ["Ghost", "Judge Detail", "Color", "Active"]
        );
        assert_eq!(header.files[0].path, "skin/bg/*.png");
        assert_eq!(
            header.offsets[4].editable,
            [false, true, true, true, true, true]
        );
        assert_eq!(commands.options.get(&900), Some(&false));
        assert_eq!(commands.options.get(&901), Some(&true));
        assert_eq!(commands.options.get(&100), Some(&true));
    }
}
