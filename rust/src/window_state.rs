//! window.txt: "x,y,width,height" plus ",max" when maximized. Same file and format as
//! the C# version.

use std::fs;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WindowState {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub maximized: bool,
}

impl WindowState {
    pub fn parse(text: &str) -> Option<Self> {
        let parts: Vec<&str> = text.trim().split(',').collect();
        if parts.len() < 4 {
            return None;
        }
        let n = |i: usize| parts[i].trim().parse::<i64>().ok();
        let (x, y, w, h) = (n(0)?, n(1)?, n(2)?, n(3)?);
        if w < 200 || h < 200 || w > 20000 || h > 20000 {
            return None;
        }
        Some(Self {
            x: x as i32,
            y: y as i32,
            width: w as u32,
            height: h as u32,
            maximized: parts.get(4).map(|s| s.trim()) == Some("max"),
        })
    }

    pub fn load() -> Option<Self> {
        Self::parse(&fs::read_to_string(crate::paths::file("window.txt")).ok()?)
    }

    pub fn save(&self) {
        let text = format!(
            "{},{},{},{}{}",
            self.x,
            self.y,
            self.width,
            self.height,
            if self.maximized { ",max" } else { "" }
        );
        let _ = fs::create_dir_all(crate::paths::data_dir());
        let _ = fs::write(crate::paths::file("window.txt"), text);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_csharp_format() {
        let s = WindowState::parse("200,150,1100,720,max").unwrap();
        assert_eq!((s.x, s.y, s.width, s.height, s.maximized), (200, 150, 1100, 720, true));
        assert!(!WindowState::parse("-8,-8,1100,720").unwrap().maximized);
        assert!(WindowState::parse("1,2,3").is_none());
        assert!(WindowState::parse("0,0,10,10").is_none());
        assert!(WindowState::parse("a,b,c,d").is_none());
    }
}
