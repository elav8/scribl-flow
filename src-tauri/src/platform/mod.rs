//! Native display coordinates stay on their originating monitor. The webview
//! receives only the local pixel size and scale, never virtual desktop offsets.
#[cfg(target_os = "macos")]
mod mac;
#[cfg(target_os = "macos")]
pub use mac::*;

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::*;
#[cfg(windows)]
mod windows_focus;

#[repr(C)]
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct Display {
    pub id: u32,
    pub width: u32,
    pub height: u32,
    pub x: i32,
    pub y: i32,
    pub scale: f64,
}

impl Display {
    pub fn len(self) -> Result<usize, &'static str> {
        if self.width == 0 || self.height == 0 || !self.scale.is_finite() || self.scale <= 0.0 {
            return Err("invalid display");
        }
        (self.width as usize)
            .checked_mul(self.height as usize)
            .filter(|pixels| *pixels <= 48 * 1024 * 1024)
            .map(|pixels| pixels * 4)
            .ok_or("display too large")
    }
}

pub type Frame = Result<Vec<u8>, &'static str>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_allocation_uses_local_pixels_only() {
        for (x, y, scale) in [(-3840, -900, 2.0), (0, 0, 1.25), (1920, -2160, 1.5)] {
            let display = Display {
                id: 1,
                width: 3840,
                height: 2160,
                x,
                y,
                scale,
            };
            assert_eq!(display.len(), Ok(33_177_600));
            assert!(Display {
                width: u32::MAX,
                ..display
            }
            .len()
            .is_err());
            assert!(Display {
                scale: f64::NAN,
                ..display
            }
            .len()
            .is_err());
        }
    }
}
