use std::collections::BTreeMap;
use std::path::PathBuf;

use crate::main_state::StateRef;
use crate::skin::property::BooleanProperty;
use crate::skin::skin_files::{self, FileMap};

/// LR2 uses a single IF/ELSEIF/ELSE state, even across included files.
#[derive(Debug, Default)]
pub struct Commands {
    pub options: BTreeMap<i32, bool>,
    skip: bool,
    matched: bool,
}

impl Commands {
    /// Returns an active command with its CSV fields, preserving empty fields.
    pub fn process_line<'a>(
        &mut self,
        line: &'a str,
        state: Option<StateRef<'_>>,
    ) -> Option<Vec<&'a str>> {
        if !line.starts_with('#') {
            return None;
        }
        let fields: Vec<_> = line.split(',').collect();
        match fields[0].to_ascii_uppercase().as_str() {
            "#IF" => {
                self.matched = self.condition(&fields[1..], state);
                self.skip = !self.matched;
            }
            "#ELSEIF" => {
                self.skip = self.matched || !self.condition(&fields[1..], state);
                self.matched |= !self.skip;
            }
            "#ELSE" => self.skip = self.matched,
            "#ENDIF" => {
                self.skip = false;
                self.matched = false;
            }
            _ => {}
        }
        if self.skip {
            return None;
        }
        if fields[0].eq_ignore_ascii_case("#SETOPTION") {
            let id = crate::java_text::parse_int(fields.get(1)?)?;
            let value = crate::java_text::parse_int(fields.get(2)?)?;
            self.options.insert(id, value >= 1);
        }
        Some(fields)
    }

    fn condition(&self, fields: &[&str], state: Option<StateRef<'_>>) -> bool {
        fields
            .iter()
            .filter(|field| !field.is_empty())
            .all(|field| {
                let Some(id) = crate::java_text::parse_int(&condition_number(field)) else {
                    return false;
                };
                if let Some(value) = id.checked_abs().and_then(|id| self.options.get(&id)) {
                    return *value == (id >= 0);
                }
                state.is_some_and(|state| {
                    BooleanProperty::from_id(id).is_some_and(|property| property.get(state))
                })
            })
    }
}

fn condition_number(field: &str) -> String {
    field
        .replace('!', "-")
        .chars()
        .filter(|c| c.is_ascii_digit() || *c == '-')
        .collect()
}

pub(super) fn skin_path(root: &str, path: &str) -> String {
    path.replace("LR2files\\Theme", root).replace('\\', "/")
}

/// LR2 image/include paths may contain unmatched quotation marks.
pub fn resolve_path(root: &str, path: &str, files: &FileMap) -> PathBuf {
    skin_files::resolve(&skin_path(root, path.replace('"', "").trim()), files)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn options_and_branches() {
        let mut commands = Commands::default();
        commands.process_line("#setoption,10,1", None);
        commands.process_line("#SETOPTION,11,-1", None);
        commands.process_line("#IF,10,!11,", None);
        assert!(commands.process_line("#IMAGE,a,", None).is_some());
        commands.process_line("#ELSEIF,10", None);
        assert!(commands.process_line("#IMAGE,b", None).is_none());
        commands.process_line("#ELSE", None);
        assert!(commands.process_line("#IMAGE,c", None).is_none());
        commands.process_line("#ENDIF", None);
        commands.process_line("#IF,!99", None);
        assert!(commands.process_line("#IMAGE,d", None).is_none());
        commands.process_line("#ELSEIF,10", None);
        assert_eq!(
            commands.process_line("#IMAGE,e,", None).unwrap(),
            ["#IMAGE", "e", ""]
        );
    }

    #[test]
    fn lr2_paths() {
        assert_eq!(
            resolve_path(
                "skin",
                " LR2files\\Theme\\parts\\*.png\" ",
                &vec![("skin/parts/*.png".into(), "a.png".into())],
            ),
            PathBuf::from("skin/parts/a.png")
        );
    }
}
