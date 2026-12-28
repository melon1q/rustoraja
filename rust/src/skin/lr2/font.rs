use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::rc::Rc;

use encoding_rs::SHIFT_JIS;

use super::{Commands, loader::numbers};
use crate::graphics::{Picture, Texture, TextureRegion};
use crate::skin::text::BitmapFont;

/// LR2 stores its character numbers as offsets into a Shift-JIS code table.
fn characters(code: i32) -> Vec<char> {
    if code == 288 {
        return vec!['〜', '～'];
    }
    let bytes = if code >= 8127 {
        (code.wrapping_add(49281) as u16).to_be_bytes()
    } else if code >= 256 {
        (code.wrapping_add(32832) as u16).to_be_bytes()
    } else {
        [0, code as u8]
    };
    let bytes = if code >= 256 { &bytes[..] } else { &bytes[1..] };
    let (decoded, _) = SHIFT_JIS.decode_without_bom_handling(bytes);
    decoded.chars().collect()
}

pub(super) fn load(path: &Path) -> Option<Rc<BitmapFont>> {
    let bytes = fs::read(path).ok()?;
    let (text, _) = SHIFT_JIS.decode_without_bom_handling(&bytes);
    let mut commands = Commands::default();
    let mut textures = HashMap::new();
    let mut glyphs = HashMap::new();
    let mut size = 0;
    let mut margin = 0;
    for line in text.split(['\r', '\n']) {
        let Some(fields) = commands.process_line(line, None) else {
            continue;
        };
        let v = numbers(&fields);
        match fields[0].to_ascii_uppercase().as_str() {
            "#S" => size = v[1],
            "#M" => margin = v[1],
            "#T" => {
                if let Some(name) = fields.get(2) {
                    let file = path
                        .parent()
                        .unwrap_or(Path::new(""))
                        .join(name.replace('\\', "/"));
                    if let Some(picture) = Picture::load_file(&file) {
                        textures.insert(v[1], Texture::new(picture.pixmap));
                    }
                }
            }
            "#R" => {
                if let Some(texture) = textures.get(&v[2]) {
                    let image = TextureRegion::new(texture.clone(), v[3], v[4], v[5], v[6]);
                    for character in characters(v[1]) {
                        glyphs.insert(character, image.clone());
                    }
                }
            }
            _ => {}
        }
    }
    Some(Rc::new(BitmapFont::from_image_glyphs(size, margin, glyphs)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lr2_character_codes() {
        assert_eq!(characters(65), ['A']);
        assert_eq!(characters(288), ['〜', '～']);
        assert_eq!(characters(0x82a0 - 32832), ['あ']);
    }
}
