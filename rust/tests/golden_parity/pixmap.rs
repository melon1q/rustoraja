use beatoraja::graphics::{Color, Pixmap};

use crate::replay;

fn hash(pixmap: &Pixmap) -> String {
    let mut crc = flate2::Crc::new();
    crc.update(pixmap.pixels());
    format!("{:x}", crc.sum())
}

#[test]
fn pixmap() {
    let mut pixmap = Pixmap::new(1, 1);
    replay("pixmap", include_str!("../golden/pixmap.txt"), |line| {
        if line.name == "new" {
            pixmap = Pixmap::new(line.arg(0), line.arg(1));
            return None;
        }
        let [r, g, b, a] = line.f32s(line.args.len() - 1).try_into().unwrap();
        let color = Color::new(r, g, b, a);
        let area = || (line.arg(0), line.arg(1), line.arg(2), line.arg(3));
        match line.name {
            "fill" => pixmap.fill(color),
            "fill_rectangle" => {
                let (x, y, width, height) = area();
                pixmap.fill_rectangle(x, y, width, height, color);
            }
            "draw_line" => {
                let (x1, y1, x2, y2) = area();
                pixmap.draw_line(x1, y1, x2, y2, color);
            }
            "draw_rectangle" => {
                let (x, y, width, height) = area();
                pixmap.draw_rectangle(x, y, width, height, color);
            }
            "fill_pointer" => pixmap.fill_pointer(line.arg(0), line.arg(1), line.arg(2), color),
            name => panic!("{name}"),
        }
        Some(hash(&pixmap))
    });
}
